//! egui/eframe adapter for the Mathcrab desktop shell, authoring canvas,
//! editor and file lifecycle.
//!
//! State mutation, editing, parsing, evaluation, geometry mapping, structural
//! authoring, file I/O and undo history live in the toolkit-free modules; this
//! file only maps events to the view model and paints the page canvas with
//! egui's `Painter`.
//!
//! Shortcuts (Ctrl = Control on Linux/Windows, Cmd on macOS):
//! - `Ctrl/Cmd+N` new blank worksheet using the current page setup,
//!   `Ctrl/Cmd+O` open, `Ctrl/Cmd+S` save, `Shift+Ctrl/Cmd+S` save as.
//!   Dropping a `.mcrab` file opens it.
//! - `Shift+Ctrl/Cmd+E` exports all pages of the worksheet to a vector PDF via
//!   the save dialog (or the injected path override in headless runs) using
//!   the persisted page setup for page box and margins. The toolbar
//!   `Export PDF…` button and `PDF` menu also export the current page or run
//!   the print/open fallback, which writes a temporary PDF and prints it or
//!   opens it in the system viewer.
//! - `Ctrl/Cmd+Shift+P` opens the Page setup dialog (Letter/A4, portrait/
//!   landscape, margins); `Ctrl/Cmd+,` opens Display preferences (System/
//!   Light/Dark theme and Reduce motion); `F1` opens the keyboard-shortcuts
//!   help dialog. Esc cancels any open dialog without applying changes.
//! - `Ctrl/Cmd+Z` undo, `Shift+Ctrl/Cmd+Z` / `Ctrl/Cmd+Y` redo. History is
//!   per document and interleaves structural region/page edits with math and
//!   text source edits; typing bursts coalesce, structural/template/paste/IME
//!   edits are single transactions.
//! - Tab/Shift+Tab move focus through toolbar controls, the worksheet canvas
//!   and region nodes (focusing a region selects it and keeps a visible focus
//!   ring); toolbar/widget focus owns Enter/Space while canvas/region focus
//!   drives region navigation. `Ctrl/Cmd+Shift+M` creates a math region and
//!   `Ctrl/Cmd+Shift+T` a text region at the insertion point, or on the
//!   active page at the default cascading position when there is none.
//!   Clicking empty page space sets a grid-snapped insertion point (dashed
//!   box); typing there starts a math region, a leading `"` a text region,
//!   and `Enter` an empty math region. Click a region to select it; toolbar
//!   placement mode creates a region on click (snapped to the grid) or by
//!   pressing `Enter`; `Enter` or `F2` edits
//!   math or plain text regions; double-click also starts editing. Text
//!   regions are plain multiline wrapped text (no inline math yet).
//! - `Ctrl/Cmd+2` inserts an interactive XY plot and `Ctrl/Cmd+7` a polar
//!   plot at the insertion point (or on the active page); inline plot
//!   placeholders edit axis limits, trace expressions and sampling variables.
//! - In edit mode: `Esc` leaves edit mode keeping the edited source and
//!   returns focus to the region, arrows/`Home`/`End`, `Ctrl/Cmd+Home`/`End`,
//!   `Shift`+movement selection, `Backspace`/`Delete`, `Enter` inserts newline,
//!   `Ctrl/Cmd+A`, `Ctrl/Cmd+C`/`X`/`V` plain UTF-8 text, `Alt+1..4` math
//!   templates (Fraction, Power, Sqrt, Parentheses). IME preedit renders at
//!   the caret and commits as one transaction.
//! - Outside edit mode: `Esc` cancels placement, then clears the insertion
//!   point, then clears the selection. Arrow
//!   keys move the selected region by 10 pt with page-boundary crossing;
//!   `Shift+Arrow` resizes by 10 pt; `Ctrl/Cmd+D` duplicates; `Delete` or
//!   `Backspace` deletes. Drag a region body to move it across pages; drag the
//!   bottom-right handle to resize. `PageUp`/`PageDown` switch the active page;
//!   toolbar buttons add/remove pages using the current page setup.
//! - Zoom/pan: `Ctrl/Cmd+Plus`/`Minus`/`0`, wheel/pinch zoom, primary/middle
//!   drag on empty canvas pans. Theme cycles from the toolbar or Display
//!   dialog; System follows the OS theme and Reduce motion disables
//!   non-essential animation and smooth scrolling.
//! - Save materialises live editor sources back into the document AST using
//!   `mathcrab-parser`; invalid math keeps its last valid AST and empty math
//!   placeholders keep their placeholder AST because `.mcrab` stores ASTs
//!   rather than source strings (see [`crate::session::materialize_worksheet_for_save`]).
//!   Autosave snapshots live under the injected recovery directory and are
//!   prompted on startup with accessible Restore/Discard actions; successful
//!   save/discard/restore cleans them up.
//! - Page setup changes never rewrite existing source-document pages unless
//!   the user explicitly activates `Apply to document pages` (one undoable
//!   structural transaction); new blank documents, newly added pages and PDF
//!   export always use the persisted setup.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{
    self, Color32, FontId, Pos2, Stroke, StrokeKind, Vec2,
    text::{LayoutJob, TextFormat},
};
use mathcrab_core::{
    CompareOp, Expr, FormatOptions, LogicalOp, Statement, Value, is_valid_identifier,
};
use mathcrab_document::{
    ComplexDisplay, ControlKind, ControlRegion, GridSize, HeaderFooterField, HeaderFooterItem,
    ImageContent, InlineNode, ListKind, NamedTextStyle, NumberStyle, PageViewMode, PlotRegion,
    Radix, RegionKind, ResultFormat, RichTextDocument, Size as DocSize, SliderOrientation,
    TableData, TextAlignment, TextScript,
};
use mathcrab_plot::{
    AxisScale, AxisStyle, Color as PlotColor, ColorMap as PlotColorMap, LineStyle as PlotLineStyle,
    MarkerSpec, PlotDrawOp, PlotKind, Projection as PlotProjection, SymbolKind as PlotSymbolKind,
    TextAnchor, TraceStyle as PlotTraceStyle,
};
use mathcrab_render::{
    Baseline, Height, LayoutOptions, LayoutStyle, Metrics, TextRole, TextShaper, TextStyle, Width,
    layout_statement_with_options, layout_with_shaper,
};

use crate::branding::{self, SPLASH_PNG, SPLASH_TEXT_STRIP};
use crate::calculation::{UnitSystemSetting, clamp_tolerance_ui, settings_summary};
use crate::controls::{self, DataImportKind};
use crate::document_history::{
    DocumentHistory, DocumentSnapshot, HistoryEntry, StructuralTransaction,
};
use crate::document_io::{
    AUTOSAVE_INTERVAL_MS, RecoverySnapshot, autosave_dir_for_preferences, default_autosave_dir,
    list_recovery_snapshots, remove_recovery_for, remove_recovery_snapshot, save_worksheet_atomic,
    write_bytes_atomic, write_recovery_snapshot,
};
use crate::document_regions::{
    self, AREA_HEADER_HEIGHT_PT, DocumentRegionDisplay, DocumentRegionKind,
};
use crate::domain::{
    Document, EvalOutcome, MATH_FONT_SIZE, REGION_PADDING, RESULT_GAP, RegionDisplay,
    RegionDisplayKind, ResultPlacement, SOURCE_FONT_SIZE, TEXT_FONT_SIZE, TEXT_LINE_HEIGHT,
    load_document, math_lines_for,
};
use crate::editor::{EditBuffer, Template};
use crate::error_tracing::{ErrorNavigation, ErrorTrace};
use crate::export::{
    HeaderFooterExportContext, PageSelection, export_pdf_with_presentation,
    export_pdf_with_presentation_to_path, worksheet_to_html_with_context,
    worksheet_to_rtf_with_context,
};
use crate::find_replace::{
    FindMatch, FindOptions, FindReplaceQuery, FindReplaceState, MatchLocation, apply_replacement,
    replace_all,
};
use crate::formatting::{
    FormattedMatrix, IdentifierLabel, ResultFormatEdit, apply_result_format_edit,
    effective_result_format, formatted_result_layout, layout_equals_result,
    region_has_custom_format,
};
use crate::functions_browser::{self, FunctionBrowser, FunctionBrowserGroup};
use crate::icons::{Icon, IconRaster, rasterize};
use crate::layout_map::MathGeometry;
use crate::page_presentation::{
    self, HEADER_FOOTER_FONT_SIZE_PT, HeaderFooterBand, HeaderFooterContext, HeaderFooterEditor,
    ResolvedHeaderFooterItem,
};
use crate::page_setup::{MAX_MARGIN_PT, Margins, PageOrientation, PageSetup, PageSize};
use crate::plot_ui::{
    self, PlotFieldId, PlotHover, PlotRenderData, add_trace as plot_add_trace,
    remove_trace as plot_remove_trace,
};
use crate::prefs::{
    MAX_RECENT_DISPLAYED, Preferences, ThemePreference, default_preferences_path, load_preferences,
    save_preferences,
};
use crate::recalc::{IncrementalEngine, RegionState};
use crate::region_arrange::{
    AlignmentEdge, ArrangeReport, SeparationAxis, align_regions, separate_regions,
};
use crate::render_bridge::{
    DrawOp, Point, Rect as DocRect, layout_to_draw_ops, math_layout_to_draw_ops,
};
use crate::ribbon_model::{
    CONSTANTS_PALETTE, ColorSwatch, GREEK_PALETTE, InputControlTool, MATRIX_OPERATORS,
    MatrixOperatorKind, OPERATOR_PALETTE, OperatorPaletteKind, PLOT_COLORMAPS, PLOT_COLORS,
    PLOT_LINE_STYLES, PLOT_SYMBOLS, PLOT_THICKNESSES, PLOT_TRACE_STYLES, RibbonAction, RibbonState,
    RibbonTab, TEXT_COLOR_PALETTE, TEXT_FONT_SIZES, TEXT_HIGHLIGHT_PALETTE, UNIT_PALETTE,
    UnitCategory,
};
use crate::rich_text_editor::{
    ActiveEmbeddedMath, CurrentTextFormat, DEFAULT_RICH_TEXT_FONT_SIZE, EMBEDDED_MATH_PAD_X,
    EMBEDDED_MATH_PAD_Y, EMBEDDED_MATH_RESULT_GAP, EmbeddedMathMetrics, HyperlinkDialog,
    HyperlinkOperation, RichTextEditor, RichTextLayout, RichTextLayoutOptions, RichTextMeasurer,
    RichTextPosition, RichTextSegmentKind, RunFont, TextFormatAction, layout_rich_text,
    parse_html_color,
};
use crate::session::{
    EditorSession, ParseState, linear_source_for_statement, materialize_worksheet_for_save,
};
use crate::startup::StartupOptions;
use crate::struct_editor::{
    InfixKind, MathEditAction, MathEditNode, MathEditOutcome, MathEditStmt, PathStep, PostfixKind,
    ProgramStatementKind, SlotMap, StructEditor,
};
use crate::symbolic_bridge::{
    SYMBOLIC_KEYWORDS, SYMBOLIC_MODIFIERS, is_known_symbolic_name, symbolic_keyword_suggestions,
};
use crate::system_fonts::{DEFAULT_TEXT_FAMILY, SYNTHETIC_BOLD_EM, system_fonts};
use crate::text_layout::{TextGeometry, TextMeasurer};
use crate::view_model::{DEFAULT_PAN, ViewState, ViewportModel, WorksheetView};
use crate::worksheet_authoring::{
    MIN_CONTENT_HEIGHT, MIN_CONTENT_WIDTH, MOVE_STEP_PT, RESIZE_STEP_PT, RegionTool,
    add_page_with_geometry, clamp_position_to_page, create_region_at, duplicate_region,
    move_region_by_paged, move_region_to_doc_point, page_at_doc_point, remove_page,
};
use crate::workspace_tabs::{CloseOutcome, WorkspaceTab, WorkspaceTabs};

/// Document size of the bottom-right resize handle in points.
const RESIZE_HANDLE_SIZE: f32 = 8.0;

/// Maximum search radius for hit-testing the resize handle in points.
const RESIZE_HANDLE_GRAB_PAD: f32 = 3.0;

/// Real proportional font-metric shaper backed by `egui::Painter::layout_job`.
///
/// Implements both [`TextShaper`] (for 2D math layout) and [`TextMeasurer`]
/// (for wrapped text regions, caret placement, selection rects, and hit-testing).
struct EguiShaper<'a> {
    painter: &'a egui::Painter,
    zoom: f32,
}

impl<'a> EguiShaper<'a> {
    fn new(painter: &'a egui::Painter, zoom: f32) -> Self {
        Self {
            painter,
            zoom: if zoom.is_finite() && zoom > 0.0 {
                zoom
            } else {
                1.0
            },
        }
    }
}

impl TextShaper for EguiShaper<'_> {
    fn measure(&self, text: &str, font_size: f32, style: TextStyle) -> Metrics {
        if !font_size.is_finite() || font_size <= 0.0 {
            return Metrics::new(Width(0.0), Height(0.0), Baseline(0.0));
        }
        let z = self.zoom.max(0.25);
        let scaled = (font_size * z).max(1.0);
        let font_id = FontId::new(scaled, math_font_family(style.bold, style.italic));
        let mut format = TextFormat::simple(font_id, Color32::WHITE);
        format.italics = false;
        let mut job = LayoutJob::default();
        job.append(text, 0.0, format);
        let galley = self.painter.layout_job(job);
        let width = (galley.size().x / z).max(0.0);
        let height = font_size * crate::export::MATH_FONT_HEIGHT_RATIO;
        let baseline = (font_size * crate::export::MATH_FONT_ASCENT_RATIO).clamp(0.0, height);
        Metrics::new(Width(width), Height(height), Baseline(baseline))
    }
}

impl TextMeasurer for EguiShaper<'_> {
    fn measure_width(&self, text: &str, font_size: f32) -> f32 {
        if text.is_empty() || !font_size.is_finite() || font_size <= 0.0 {
            return 0.0;
        }
        let z = self.zoom.max(0.25);
        let scaled = (font_size * z).max(1.0);
        let job = LayoutJob::simple_singleline(
            text.to_string(),
            FontId::new(scaled, rich_text_font_family(None, false, false)),
            Color32::WHITE,
        );
        (self.painter.layout_job(job).size().x / z).max(0.0)
    }
}

/// Build the 2D typeset layout of an inline evaluation outcome.
///
/// Handles 2D matrix results, scientific notation with superscript exponents,
/// stacked fractions/mixed numbers and bold-italic unit suffixes. When
/// `unit_slot` is present on an actively edited evaluation, the trailing unit
/// suffix is stripped because the editable unit slot renders it separately.
fn display_result_layout(
    outcome: &crate::domain::EvalOutcome,
    result_matrix: Option<&FormattedMatrix>,
    unit_slot: Option<&str>,
    style: &LayoutStyle,
    shaper: &dyn TextShaper,
) -> Option<mathcrab_render::LayoutBox> {
    if outcome.placement() != ResultPlacement::Inline {
        return None;
    }
    if let Some(grid) = result_matrix {
        return Some(grid.to_layout(style, shaper));
    }
    let raw = outcome.sheet_text();
    let mut text = raw.strip_prefix("= ").unwrap_or(&raw).trim().to_string();
    if let Some(unit) = unit_slot.map(str::trim).filter(|unit| !unit.is_empty()) {
        let suffix = format!(" {unit}");
        if let Some(stripped) = text.strip_suffix(&suffix) {
            text = stripped.trim_end().to_string();
        }
    }
    Some(formatted_result_layout(&text, style, shaper))
}

fn is_unit_symbol_in_scope(name: &str, defined: &HashSet<String>) -> bool {
    mathcrab_core::lookup_unit_info(name).is_some() && !defined.contains(name)
}

fn collect_program_step_names(step: &mathcrab_core::ProgramStep, out: &mut HashSet<String>) {
    use mathcrab_core::ProgramStep;
    match step {
        ProgramStep::LocalAssign { target, expr } => {
            if let Expr::Ident(name) = target {
                out.insert(name.clone());
            }
            collect_expr_program_names(expr, out);
        }
        ProgramStep::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            collect_expr_program_names(condition, out);
            for step in then_body {
                collect_program_step_names(step, out);
            }
            for branch in branches {
                collect_expr_program_names(&branch.condition, out);
                for step in &branch.body {
                    collect_program_step_names(step, out);
                }
            }
            if let Some(body) = else_body {
                for step in body {
                    collect_program_step_names(step, out);
                }
            }
        }
        ProgramStep::For {
            var,
            iterable,
            body,
        } => {
            out.insert(var.clone());
            collect_expr_program_names(iterable, out);
            for step in body {
                collect_program_step_names(step, out);
            }
        }
        ProgramStep::While { condition, body } => {
            collect_expr_program_names(condition, out);
            for step in body {
                collect_program_step_names(step, out);
            }
        }
        ProgramStep::Try { body, on_error } => {
            for step in body.iter().chain(on_error.iter()) {
                collect_program_step_names(step, out);
            }
        }
        ProgramStep::Return(expr) | ProgramStep::Expr(expr) => {
            collect_expr_program_names(expr, out);
        }
        ProgramStep::Break | ProgramStep::Continue => {}
    }
}

fn collect_expr_program_names(expr: &Expr, out: &mut HashSet<String>) {
    match expr {
        Expr::Number(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::AffineQuantity { .. }
        | Expr::Ident(_) => {}
        Expr::Neg(inner) | Expr::Not(inner) => collect_expr_program_names(inner, out),
        Expr::Call { args, .. } | Expr::Vector(args) => {
            for arg in args {
                collect_expr_program_names(arg, out);
            }
        }
        Expr::Binary { lhs, rhs, .. }
        | Expr::Compare { lhs, rhs, .. }
        | Expr::Logical { lhs, rhs, .. } => {
            collect_expr_program_names(lhs, out);
            collect_expr_program_names(rhs, out);
        }
        Expr::Matrix { data, .. } => {
            for item in data {
                collect_expr_program_names(item, out);
            }
        }
        Expr::Range { start, next, end } => {
            collect_expr_program_names(start, out);
            if let Some(next) = next {
                collect_expr_program_names(next, out);
            }
            collect_expr_program_names(end, out);
        }
        Expr::Index { target, indices } => {
            collect_expr_program_names(target, out);
            for index in indices {
                collect_expr_program_names(index, out);
            }
        }
        Expr::Derivative { order, body, .. } | Expr::PartialDerivative { order, body, .. } => {
            if let Some(order) = order {
                collect_expr_program_names(order, out);
            }
            collect_expr_program_names(body, out);
        }
        Expr::Integral {
            lower, upper, body, ..
        } => {
            collect_expr_program_names(lower, out);
            collect_expr_program_names(upper, out);
            collect_expr_program_names(body, out);
        }
        Expr::Summation { bounds, body, .. } | Expr::Product { bounds, body, .. } => {
            match bounds {
                mathcrab_core::IterationBounds::Bounds { lower, upper } => {
                    collect_expr_program_names(lower, out);
                    collect_expr_program_names(upper, out);
                }
                mathcrab_core::IterationBounds::Range(range) => {
                    collect_expr_program_names(range, out);
                }
            }
            collect_expr_program_names(body, out);
        }
        Expr::Limit { target, body, .. } => {
            collect_expr_program_names(target, out);
            collect_expr_program_names(body, out);
        }
        Expr::Gradient { body, .. } => collect_expr_program_names(body, out),
        Expr::Program(steps) => {
            for step in steps {
                collect_program_step_names(step, out);
            }
        }
    }
}

fn collect_edit_program_step_names(
    step: &crate::struct_editor::ProgramStepEdit,
    out: &mut HashSet<String>,
) {
    use crate::struct_editor::ProgramStepEdit;
    match step {
        ProgramStepEdit::LocalAssign { target, expr } => {
            if let MathEditNode::Token(name) = target {
                let trimmed = name.trim();
                if is_valid_identifier(trimmed) {
                    out.insert(trimmed.to_string());
                }
            }
            collect_edit_node_program_names(expr, out);
        }
        ProgramStepEdit::If {
            condition,
            then_body,
            branches,
            else_body,
        } => {
            collect_edit_node_program_names(condition, out);
            for step in then_body {
                collect_edit_program_step_names(step, out);
            }
            for branch in branches {
                collect_edit_node_program_names(&branch.condition, out);
                for step in &branch.body {
                    collect_edit_program_step_names(step, out);
                }
            }
            if let Some(body) = else_body {
                for step in body {
                    collect_edit_program_step_names(step, out);
                }
            }
        }
        ProgramStepEdit::For {
            var,
            iterable,
            body,
        } => {
            if let MathEditNode::Token(name) = var {
                let trimmed = name.trim();
                if is_valid_identifier(trimmed) {
                    out.insert(trimmed.to_string());
                }
            }
            collect_edit_node_program_names(iterable, out);
            for step in body {
                collect_edit_program_step_names(step, out);
            }
        }
        ProgramStepEdit::While { condition, body } => {
            collect_edit_node_program_names(condition, out);
            for step in body {
                collect_edit_program_step_names(step, out);
            }
        }
        ProgramStepEdit::Try { body, on_error } => {
            for step in body.iter().chain(on_error.iter()) {
                collect_edit_program_step_names(step, out);
            }
        }
        ProgramStepEdit::Expr(node) | ProgramStepEdit::Return(node) => {
            collect_edit_node_program_names(node, out);
        }
        ProgramStepEdit::Break | ProgramStepEdit::Continue => {}
    }
}

fn collect_edit_node_program_names(node: &MathEditNode, out: &mut HashSet<String>) {
    match node {
        MathEditNode::Placeholder | MathEditNode::Token(_) | MathEditNode::StringLit(_) => {}
        MathEditNode::Unary { operand, .. } | MathEditNode::Postfix { operand, .. } => {
            collect_edit_node_program_names(operand, out);
        }
        MathEditNode::Sqrt(inner) | MathEditNode::Parens(inner) | MathEditNode::Abs(inner) => {
            collect_edit_node_program_names(inner, out);
        }
        MathEditNode::Binary { lhs, rhs, .. }
        | MathEditNode::Compare { lhs, rhs, .. }
        | MathEditNode::Logical { lhs, rhs, .. }
        | MathEditNode::Infix { lhs, rhs, .. } => {
            collect_edit_node_program_names(lhs, out);
            collect_edit_node_program_names(rhs, out);
        }
        MathEditNode::Fraction { num, den } => {
            collect_edit_node_program_names(num, out);
            collect_edit_node_program_names(den, out);
        }
        MathEditNode::Power { base, exp } => {
            collect_edit_node_program_names(base, out);
            collect_edit_node_program_names(exp, out);
        }
        MathEditNode::NthRoot { index, radicand } => {
            collect_edit_node_program_names(index, out);
            collect_edit_node_program_names(radicand, out);
        }
        MathEditNode::Call { args, .. } => {
            for arg in args {
                collect_edit_node_program_names(arg, out);
            }
        }
        MathEditNode::Index { target, indices } => {
            collect_edit_node_program_names(target, out);
            for index in indices {
                collect_edit_node_program_names(index, out);
            }
        }
        MathEditNode::Matrix { cells, .. } => {
            for cell in cells {
                collect_edit_node_program_names(cell, out);
            }
        }
        MathEditNode::Range { start, next, end } => {
            collect_edit_node_program_names(start, out);
            if let Some(next) = next {
                collect_edit_node_program_names(next, out);
            }
            collect_edit_node_program_names(end, out);
        }
        MathEditNode::Derivative {
            var, order, body, ..
        } => {
            collect_edit_node_program_names(var, out);
            if let Some(order) = order {
                collect_edit_node_program_names(order, out);
            }
            collect_edit_node_program_names(body, out);
        }
        MathEditNode::Integral {
            var,
            lower,
            upper,
            body,
        } => {
            collect_edit_node_program_names(var, out);
            collect_edit_node_program_names(lower, out);
            collect_edit_node_program_names(upper, out);
            collect_edit_node_program_names(body, out);
        }
        MathEditNode::BigOperator {
            var,
            lower,
            upper,
            body,
            ..
        } => {
            collect_edit_node_program_names(var, out);
            collect_edit_node_program_names(lower, out);
            if let Some(upper) = upper {
                collect_edit_node_program_names(upper, out);
            }
            collect_edit_node_program_names(body, out);
        }
        MathEditNode::Limit {
            var, target, body, ..
        } => {
            collect_edit_node_program_names(var, out);
            collect_edit_node_program_names(target, out);
            collect_edit_node_program_names(body, out);
        }
        MathEditNode::Gradient { vars, body } => {
            for var in vars {
                collect_edit_node_program_names(var, out);
            }
            collect_edit_node_program_names(body, out);
        }
        MathEditNode::Program(steps) => {
            for step in steps {
                collect_edit_program_step_names(step, out);
            }
        }
    }
}

fn collect_statement_local_names(stmt: &Statement, out: &mut HashSet<String>) {
    match stmt {
        Statement::Define { expr, .. } | Statement::GlobalDefine { expr, .. } => {
            collect_expr_program_names(expr, out);
        }
        Statement::DefineFunction { name, params, body } => {
            let _ = name;
            for param in params {
                out.insert(param.clone());
            }
            collect_expr_program_names(body, out);
        }
        Statement::Evaluate(expr) => collect_expr_program_names(expr, out),
        Statement::SymbolicEval { expr, keywords, .. } => {
            collect_expr_program_names(expr, out);
            for keyword in keywords {
                for arg in &keyword.arguments {
                    collect_expr_program_names(arg, out);
                }
            }
        }
    }
}

fn collect_edit_stmt_local_names(stmt: &MathEditStmt, out: &mut HashSet<String>) {
    match stmt {
        MathEditStmt::Bare(node) => collect_edit_node_program_names(node, out),
        MathEditStmt::Define { lhs, rhs } | MathEditStmt::GlobalDefine { lhs, rhs } => {
            if let MathEditNode::Call { args, .. } = lhs {
                for arg in args {
                    if let MathEditNode::Token(name) = arg {
                        let trimmed = name.trim();
                        if is_valid_identifier(trimmed) {
                            out.insert(trimmed.to_string());
                        }
                    }
                }
            }
            collect_edit_node_program_names(rhs, out);
        }
        MathEditStmt::Evaluate { expr, .. } => collect_edit_node_program_names(expr, out),
        MathEditStmt::SymbolicEval { expr, keywords, .. } => {
            collect_edit_node_program_names(expr, out);
            for keyword in keywords {
                for arg in &keyword.args {
                    collect_edit_node_program_names(arg, out);
                }
            }
        }
    }
}

static TEMP_PDF_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
struct ActiveGeometry {
    region_id: u64,
    content_origin: Point,
    lines: crate::domain::MathLineLayout,
    layout_geometry: Option<MathGeometry>,
    linear_geometry: MathGeometry,
    parsed_valid: bool,
}

impl ActiveGeometry {
    fn source_offset_at(&self, local: Point) -> usize {
        if let Some(source_y) = self.lines.source_y {
            let source_bottom = source_y + crate::domain::SOURCE_LINE_HEIGHT;
            if local.y >= source_y - 1.0 && local.y <= source_bottom + 1.0 {
                return self.linear_geometry.hit_test(Point {
                    x: local.x,
                    y: local.y - source_y,
                });
            }
        }
        if self.parsed_valid
            && let Some(layout_geometry) = &self.layout_geometry
        {
            return layout_geometry.hit_test(local);
        }
        let source_y = self.lines.source_y.unwrap_or(0.0);
        self.linear_geometry.hit_test(Point {
            x: local.x,
            y: local.y - source_y,
        })
    }
}

#[derive(Debug, Clone)]
struct ActiveTextGeometry {
    region_id: u64,
    content_origin: Point,
    geometry: TextGeometry,
}

#[derive(Debug, Clone)]
struct ActiveRichGeometry {
    region_id: u64,
    content_origin: Point,
    layout: RichTextLayout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FindField {
    Find,
    Replace,
}

#[derive(Debug, Clone)]
struct HyperlinkDialogState {
    region_id: u64,
    dialog: HyperlinkDialog,
    focus_address: bool,
}

/// Serif math font families registered in `install_ui_font` (Mathcad-style
/// Liberation Serif regular/italic/bold/bold-italic, with sans fallback for
/// glyphs outside the serif face).
const MATH_FONT_REGULAR_FAMILY: &str = "mathcrab-math-regular";
const MATH_FONT_ITALIC_FAMILY: &str = "mathcrab-math-italic";
const MATH_FONT_BOLD_FAMILY: &str = "mathcrab-math-bold";
const MATH_FONT_BOLD_ITALIC_FAMILY: &str = "mathcrab-math-bold-italic";

fn math_font_family(bold: bool, italic: bool) -> egui::FontFamily {
    let name = match (bold, italic) {
        (true, true) => MATH_FONT_BOLD_ITALIC_FAMILY,
        (true, false) => MATH_FONT_BOLD_FAMILY,
        (false, true) => MATH_FONT_ITALIC_FAMILY,
        (false, false) => MATH_FONT_REGULAR_FAMILY,
    };
    egui::FontFamily::Name(name.into())
}

/// Prefix of the egui family names that [`TextFontProvider`] resolves.
const TEXT_FONT_PREFIX: &str = "mathcrab-text:";

/// egui family that renders worksheet text in a document font. Any name is
/// valid: [`TextFontProvider`] loads it, or a substitute, on first use.
fn rich_text_font_family(family: Option<&str>, bold: bool, italic: bool) -> egui::FontFamily {
    let style = match (bold, italic) {
        (false, false) => "regular",
        (true, false) => "bold",
        (false, true) => "italic",
        (true, true) => "bold-italic",
    };
    let family = family.unwrap_or(DEFAULT_TEXT_FAMILY);
    egui::FontFamily::Name(format!("{TEXT_FONT_PREFIX}{style}:{family}").into())
}

/// Gives egui the installed font behind each [`rich_text_font_family`] name.
///
/// egui asks once per family, the first time text uses it, so choosing a font
/// takes effect in the same frame and unused fonts are never read.
struct TextFontProvider {
    /// Bundled fonts for characters the chosen font lacks.
    fallbacks: Vec<egui::epaint::text::FontInsert>,
}

impl egui::epaint::text::FontProvider for TextFontProvider {
    fn fonts_for_family(&self, family: &egui::FontFamily) -> Vec<egui::epaint::text::FontInsert> {
        let egui::FontFamily::Name(name) = family else {
            return Vec::new();
        };
        let Some((style, family)) = name
            .strip_prefix(TEXT_FONT_PREFIX)
            .and_then(|rest| rest.split_once(':'))
        else {
            return Vec::new();
        };
        let font = system_fonts().resolve(
            Some(family),
            style.starts_with("bold"),
            style.ends_with("italic"),
        );
        let mut data = egui::FontData::from_blob(font.data, font.index);
        if let Some(weight) = font.weight_axis {
            data.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", weight)]);
        }
        let mut chain = vec![egui::epaint::text::FontInsert::new(
            &font.key,
            data,
            Vec::new(),
        )];
        chain.extend(self.fallbacks.iter().cloned());
        chain
    }
}

/// Paint one line of worksheet text with its baseline at `origin.y`, so runs
/// in different fonts line up with each other and with inline math.
fn paint_rich_text(
    painter: &egui::Painter,
    origin: Pos2,
    text: &str,
    size: f32,
    font: &RunFont<'_>,
    color: Color32,
) {
    let resolved = system_fonts().resolve(font.family, font.bold, font.italic);
    let mut format = TextFormat::simple(
        FontId::new(
            size,
            rich_text_font_family(font.family, font.bold, font.italic),
        ),
        color,
    );
    format.italics = resolved.synthetic_italic;
    let galley = painter.layout_job(LayoutJob::single_section(text.to_owned(), format));
    let baseline = galley
        .rows
        .first()
        .and_then(|row| row.glyphs.first().map(|glyph| row.pos.y + glyph.pos.y))
        .unwrap_or(size);
    let top_left = Pos2::new(origin.x, origin.y - baseline);
    if resolved.synthetic_bold {
        let offset = Vec2::new(size * SYNTHETIC_BOLD_EM, 0.0);
        painter.galley(top_left + offset, galley.clone(), color);
    }
    painter.galley(top_left, galley, color);
}

/// Real font-metric measurer for rich text canvas layout.
struct CanvasRichTextMeasurer<'a> {
    painter: &'a egui::Painter,
    zoom: f32,
}

impl CanvasRichTextMeasurer<'_> {
    fn scaled(&self, font_size: f32) -> f32 {
        (font_size * self.zoom.max(0.25)).max(1.0)
    }
}

impl RichTextMeasurer for CanvasRichTextMeasurer<'_> {
    fn measure_text(&self, text: &str, font: &RunFont<'_>) -> f32 {
        if text.is_empty() || !font.size_pt.is_finite() || font.size_pt <= 0.0 {
            return 0.0;
        }
        let z = self.zoom.max(0.25);
        let font_id = FontId::new(
            self.scaled(font.size_pt),
            rich_text_font_family(font.family, font.bold, font.italic),
        );
        let mut format = TextFormat::simple(font_id, Color32::WHITE);
        format.italics = false;
        let mut job = LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        job.append(text, 0.0, format);
        (self.painter.layout_job(job).size().x / z).max(0.0)
    }

    fn measure_embedded_math(
        &self,
        statement: &Statement,
        result_text: Option<&str>,
        base_font_size: f32,
    ) -> EmbeddedMathMetrics {
        let shaper = EguiShaper::new(self.painter, self.zoom);
        let style = LayoutStyle::new(base_font_size);
        let layout =
            layout_statement_with_options(statement, &style, &shaper, LayoutOptions::default());
        let result = result_text
            .filter(|text| !text.is_empty())
            .map(|text| crate::formatting::embedded_result_layout(text, &style, &shaper));
        EmbeddedMathMetrics::around(&layout, result.as_ref(), base_font_size)
    }
}

fn color32_from_html(value: &str) -> Option<Color32> {
    parse_html_color(value).map(|[r, g, b, a]| Color32::from_rgba_unmultiplied(r, g, b, a))
}

/// Visual Mathcad-style color picker popup: a clear "Automatic" / "No
/// Highlight" action plus a grid of real painted color swatches with hover
/// names and hex tooltips. Returns `Some(None)` for the clear action,
/// `Some(Some(hex))` for a chosen swatch, or `None` when nothing was clicked.
fn color_swatch_picker(
    ui: &mut egui::Ui,
    grid_id: &str,
    swatches: &[ColorSwatch],
    skip_name: &str,
    selected_hex: Option<&str>,
    clear_label: &str,
    clear_tooltip: &str,
) -> Option<Option<String>> {
    let mut choice = None;
    let palette = Palette::for_theme(ui.visuals().dark_mode);
    let clear_selected = selected_hex.is_none_or(|hex| hex.trim().is_empty());
    if ui
        .selectable_label(clear_selected, clear_label)
        .on_hover_text(clear_tooltip)
        .clicked()
    {
        choice = Some(None);
    }
    let colors: Vec<&ColorSwatch> = swatches
        .iter()
        .filter(|swatch| swatch.name != skip_name)
        .collect();
    let base_border = if ui.visuals().dark_mode {
        Color32::from_rgba_unmultiplied(255, 255, 255, 120)
    } else {
        Color32::from_rgba_unmultiplied(0, 0, 0, 75)
    };
    let mut hovered_name: Option<&'static str> = None;
    egui::Grid::new(grid_id)
        .num_columns(5)
        .spacing(Vec2::new(4.0, 4.0))
        .show(ui, |ui| {
            for (index, swatch) in colors.iter().enumerate() {
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::click());
                let fill = color32_from_html(swatch.hex)
                    .unwrap_or_else(|| Color32::from_rgb(0x80, 0x80, 0x80));
                let selected = selected_hex.is_some_and(|hex| hex.eq_ignore_ascii_case(swatch.hex));
                let hovered = response.hovered();
                if hovered {
                    hovered_name = Some(swatch.name);
                }
                let painter = ui.painter();
                let swatch_rect = rect.shrink(1.0);
                painter.rect_filled(swatch_rect, 3.0, fill);
                let border = if hovered {
                    Stroke::new(2.0, palette.focus)
                } else if selected {
                    Stroke::new(2.0, palette.accent_text)
                } else {
                    Stroke::new(1.0, base_border)
                };
                painter.rect_stroke(swatch_rect, 3.0, border, StrokeKind::Inside);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, swatch.name)
                });
                let response = response.on_hover_text(format!("{} ({})", swatch.name, swatch.hex));
                if response.clicked() {
                    choice = Some(Some(swatch.hex.to_string()));
                }
                if (index + 1) % 5 == 0 {
                    ui.end_row();
                }
            }
        });
    let info = hovered_name.or_else(|| {
        colors
            .iter()
            .find(|swatch| selected_hex.is_some_and(|hex| hex.eq_ignore_ascii_case(swatch.hex)))
            .map(|swatch| swatch.name)
    });
    if let Some(name) = info {
        ui.label(egui::RichText::new(name).weak().small());
    } else {
        ui.label(egui::RichText::new("Choose a color").weak().small());
    }
    choice
}

/// Window width in points below which the Ribbon's quick actions (Undo, Redo,
/// Calculate, Shortcuts) drop their long labels.
const RIBBON_FULL_LABELS_MIN_WIDTH: f32 = 1180.0;

/// Announce `response` as `name` even when the button shows a shorter label.
fn name_button(response: egui::Response, name: &str) -> egui::Response {
    let enabled = response.enabled();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    response
}

fn layout_rich_region(
    document: &RichTextDocument,
    outcomes: &std::collections::BTreeMap<u64, Option<crate::domain::EvalOutcome>>,
    wrap_width: f32,
    painter: &egui::Painter,
    zoom: f32,
    active_embedded: Option<(u64, &StructEditor)>,
) -> RichTextLayout {
    let mut embedded_results = std::collections::BTreeMap::new();
    for (id, outcome) in outcomes {
        if let Some(outcome) = outcome {
            embedded_results.insert(*id, outcome.embedded_text());
        }
    }
    let active_metrics = active_embedded.map(|(id, editor)| {
        let shaper = EguiShaper::new(painter, zoom);
        let style = LayoutStyle::new(TEXT_FONT_SIZE);
        let eval_text = embedded_eval_text_for_struct(editor, outcomes.get(&id));
        let (layout_box, _) =
            editor.to_layout_box_with_eval_and_units(&style, &shaper, eval_text.as_deref(), None);
        let math_width = layout_box.width().0.max(0.0);
        let math_height = layout_box.height().0.max(TEXT_FONT_SIZE * 0.8);
        let math_baseline = layout_box.baseline().0.max(TEXT_FONT_SIZE * 0.8);
        ActiveEmbeddedMath {
            id,
            metrics: EmbeddedMathMetrics {
                width: EMBEDDED_MATH_PAD_X * 2.0 + math_width,
                height: (math_height + EMBEDDED_MATH_PAD_Y * 2.0).max(TEXT_FONT_SIZE * 1.2),
                baseline: math_baseline + EMBEDDED_MATH_PAD_Y,
            },
        }
    });
    let measurer = CanvasRichTextMeasurer { painter, zoom };
    layout_rich_text(
        document,
        wrap_width,
        TEXT_FONT_SIZE,
        &measurer,
        &RichTextLayoutOptions {
            embedded_results,
            active_embedded: active_metrics,
        },
    )
}

/// Raw inline evaluation text (without the leading `= `) for an actively
/// edited embedded math structural editor when its statement is an evaluation.
fn embedded_eval_text_for_struct(
    editor: &StructEditor,
    outcome: Option<&Option<crate::domain::EvalOutcome>>,
) -> Option<String> {
    if !matches!(editor.stmt(), MathEditStmt::Evaluate { .. }) {
        return None;
    }
    let outcome = outcome.and_then(|outcome| outcome.as_ref())?;
    let raw = outcome.embedded_text();
    let value = raw.strip_prefix("= ").unwrap_or(&raw);
    (!value.trim().is_empty()).then(|| value.trim().to_string())
}

#[derive(Debug, Clone)]
struct RegionDrag {
    region_id: u64,
    before: DocumentSnapshot,
    grab_offset: Point,
    last_doc: Option<Point>,
    area_bounds: Option<(usize, mathcrab_document::Position, f32, f32, f32)>,
}

#[derive(Debug, Clone)]
struct ResizeDrag {
    region_id: u64,
    before: DocumentSnapshot,
    start_doc: Point,
    start_bounds: crate::domain::Size,
}

/// Active camera-orbit drag inside a 3D plot region.
#[derive(Debug, Clone)]
struct Plot3DDrag {
    region_id: u64,
    before: DocumentSnapshot,
    last_screen: Pos2,
}

#[derive(Debug, Clone, Copy)]
struct MarqueeDrag {
    start_doc: Point,
    current_doc: Point,
}

/// One top-level region copied to the internal region clipboard.
#[derive(Debug, Clone)]
struct ClippedRegion {
    region: mathcrab_document::Region,
    size: Option<mathcrab_document::Size>,
    nested_sizes: std::collections::BTreeMap<u64, Option<mathcrab_document::Size>>,
}

#[derive(Debug, Clone)]
struct TableEditorState {
    region_id: u64,
    draft: TableData,
    before: DocumentSnapshot,
}

/// Active inline plot expression field editor.
#[derive(Debug, Clone)]
struct PlotFieldEdit {
    region_id: u64,
    field: PlotFieldId,
    before: DocumentSnapshot,
    buffer: EditBuffer,
    original: String,
    changed: bool,
}

/// Snapshot of active-plot ribbon state copied before building the ribbon UI.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PlotRibbonInfo {
    kind: PlotKind,
    trace_count: usize,
    active_trace: usize,
    trace_style: PlotTraceStyle,
    line_style: PlotLineStyle,
    thickness: f32,
    symbol: PlotSymbolKind,
    color: PlotColor,
    log_x: bool,
    log_y: bool,
    boxed: bool,
    gridlines_x: bool,
    gridlines_y: bool,
    marker_count: usize,
    legend_visible: bool,
    show_axis_expressions: bool,
    equal_scale: bool,
    contour_filled: bool,
    contour_labels: bool,
    contour_colorbar: bool,
    plot3d_wireframe: bool,
    plot3d_surface_fill: bool,
    plot3d_use_colormap: bool,
    plot3d_colormap: PlotColorMap,
    plot3d_perspective: bool,
    plot3d_colorbar: bool,
}

/// Default egui animation duration when reduced motion is disabled.
const DEFAULT_ANIMATION_TIME: f32 = 0.2;
/// Font family for UI chrome (Inter first, then egui's defaults as fallback).
/// The worksheet canvas keeps the proportional family.
const UI_FONT_FAMILY: &str = "mathcrab-ui";
/// Logical edge length of toolbar and menu icons, in points.
const ICON_PT: f32 = 16.0;
/// Seconds the startup splash stays fully visible.
const SPLASH_HOLD_S: f64 = 1.4;
/// Seconds the startup splash fades out (skipped with reduce motion).
const SPLASH_FADE_S: f64 = 0.3;

/// Spacing of the worksheet layout grid in points; insertion points snap to it.
///
/// Mathcad's US Standard grid cell is 0.2 in = 14.4 pt.
pub const GRID_PT: f32 = 14.4;

/// Every n-th grid line is drawn slightly stronger (5 × 14.4 pt = 1 inch).
#[allow(dead_code)]
const GRID_MAJOR_EVERY: i32 = 5;

/// Grid lines closer than this many screen pixels are not drawn.
const MIN_GRID_SCREEN_PX: f32 = 5.0;

/// Visible rows of a status-bar error/notice before it is elided with `…`.
/// Assistive technology and the hover tooltip still get the full message.
const STATUS_BANNER_MAX_ROWS: usize = 3;

/// Size of the dashed insertion placeholder in points.
const INSERTION_BOX: DocSize = DocSize {
    width: 24.0,
    height: 20.0,
};

/// Font size of the error message strip beneath the current region, in points.
const ERROR_STRIP_FONT_SIZE: f32 = 9.0;
/// Widest line of the error message strip before it wraps, in points.
const ERROR_STRIP_WRAP_PT: f32 = 300.0;

/// Where the next region is created after a click on empty page space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InsertionPoint {
    /// Zero-based page index.
    pub page: usize,
    /// Grid-snapped position in points from the page's top-left corner.
    pub pos: mathcrab_document::Position,
    /// Collapsible area that will adopt the next typed/created region.
    pub parent_area: Option<u64>,
    /// Solve block band that will adopt the next typed/created equation.
    pub parent_band: Option<(u64, mathcrab_document::SolveBlockRole)>,
}

/// Resize and draft state for the display preferences dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DisplaySettingsDraft {
    theme: ThemePreference,
    reduce_motion: bool,
    show_grid: bool,
}

/// Desktop application state and egui view.
#[derive(Debug)]
pub struct MathcrabApp {
    document: Document,
    sheet: WorksheetView,
    model: ViewportModel,
    preferences: Preferences,
    prefs_path: Option<PathBuf>,
    autosave_dir: Option<PathBuf>,
    status_error: Option<String>,
    status_notice: Option<String>,
    export_path_override: Option<PathBuf>,
    last_title: String,
    last_canvas_size: Vec2,
    editor: EditorSession,
    struct_editor: Option<(u64, StructEditor)>,
    struct_select_all: bool,
    active_slot_map: Option<(u64, SlotMap)>,
    ribbon_state: RibbonState,
    display_units: HashMap<u64, String>,
    evaluator: IncrementalEngine,
    last_sheet_revision: u64,
    last_sheet_active: Option<u64>,
    last_structure_revision: u64,
    structure_revision: u64,
    active_geometry: Option<ActiveGeometry>,
    active_text_geometry: Option<ActiveTextGeometry>,
    active_rich_geometry: Option<ActiveRichGeometry>,
    drag_selection_anchor: Option<(u64, usize)>,
    rich_drag_anchor: Option<(u64, RichTextPosition)>,
    find_open: bool,
    find_text: String,
    find_replace_text: String,
    find_options: FindOptions,
    find_state: FindReplaceState,
    find_field_focus: Option<FindField>,
    find_field_focused: bool,
    find_status_message: Option<String>,
    find_last_revision: u64,
    find_last_structure_revision: u64,
    hyperlink_dialog: Option<HyperlinkDialogState>,
    history: DocumentHistory,
    placement: Option<RegionTool>,
    insertion: Option<InsertionPoint>,
    current_page: usize,
    region_drag: Option<RegionDrag>,
    resize_drag: Option<ResizeDrag>,
    plot3d_drag: Option<Plot3DDrag>,
    marquee: Option<MarqueeDrag>,
    workspace: WorkspaceTabs,
    header_footer_editor: Option<HeaderFooterEditor>,
    header_footer_before: Option<DocumentSnapshot>,
    table_editor: Option<TableEditorState>,
    error_trace: ErrorTrace,
    recovery_pending: Vec<RecoverySnapshot>,
    last_autosave_ms: u64,
    page_setup_dialog: Option<PageSetup>,
    display_dialog: Option<DisplaySettingsDraft>,
    shortcuts_dialog_open: bool,
    about_dialog_open: bool,
    dialog_focus_pending: bool,
    art: Art,
    splash: Splash,
    fonts_installed: bool,
    last_applied_theme: Option<ThemePreference>,
    last_applied_reduce_motion: Option<bool>,
    focus_is_canvas: bool,
    pending_region_focus: Option<u64>,
    last_focused_region: Option<u64>,
    plot_field_edit: Option<PlotFieldEdit>,
    plot_active_trace: usize,
    plot_crosshair: bool,
    plot_hover: Option<(u64, PlotHover)>,
    matrix_picker_rows: usize,
    matrix_picker_cols: usize,
    active_label: IdentifierLabel,
    functions_browser: FunctionBrowser,
    /// Focus the function search field on the next frame (`F2`).
    functions_browser_focus_pending: bool,
    control_edit_before: Option<(u64, DocumentSnapshot)>,
    /// Canvas text events deferred until after same-frame pointer handling.
    pending_canvas_text: String,
    /// Last pointer position over a worksheet page (page, page-local point).
    last_pointer_doc_point: Option<(usize, mathcrab_document::Position)>,
    /// Region whose keyboard focus should be surrendered on the next paint
    /// (used after Enter commits a region and clears selection).
    surrender_region_focus: Option<u64>,
    /// Newly-created empty math region that should be removed if abandoned.
    prune_empty_region_on_exit: Option<u64>,
    /// Internal structural clipboard for worksheet region Copy/Cut/Paste.
    region_clipboard: Vec<ClippedRegion>,
    /// Plain-text summary placed on the system clipboard with copied regions.
    region_clipboard_summary: String,
}

/// Pending interactive input-control edit collected while rendering widgets.
#[derive(Debug, Clone, PartialEq)]
enum ControlChange {
    Slider(u64, f64),
    CheckBox(u64, bool),
    ComboBox(u64, usize),
    TextBox(u64, String),
    RadioButton(u64, usize),
}

impl ControlChange {
    fn region_id(&self) -> u64 {
        match self {
            Self::Slider(id, _)
            | Self::CheckBox(id, _)
            | Self::ComboBox(id, _)
            | Self::TextBox(id, _)
            | Self::RadioButton(id, _) => *id,
        }
    }
}

impl MathcrabApp {
    /// Construct the application using default OS preferences and recovery paths.
    pub fn new(options: StartupOptions) -> Self {
        Self::with_paths(options, default_preferences_path(), default_autosave_dir())
    }

    /// Show the startup splash over the first frames (the desktop binary does;
    /// headless tests do not, so it never covers their first clicks). Any
    /// click or key press dismisses it early.
    #[must_use]
    pub fn with_splash(mut self) -> Self {
        self.splash = Splash::Pending;
        self
    }

    /// Whether the startup splash is currently shown or about to be.
    pub fn splash_visible(&self) -> bool {
        !matches!(self.splash, Splash::Off)
    }

    /// Whether the About dialog is open.
    pub fn about_dialog_open(&self) -> bool {
        self.about_dialog_open
    }

    /// Construct the application with an explicit (or disabled) preferences path.
    ///
    /// Recovery snapshots are stored in a sibling `recovery` directory under
    /// the preferences parent so tests never touch the real user home. Pass
    /// `None` to disable both preferences and autosave.
    pub fn with_preferences_path(options: StartupOptions, prefs_path: Option<PathBuf>) -> Self {
        let autosave_dir = prefs_path.as_deref().and_then(autosave_dir_for_preferences);
        Self::with_paths(options, prefs_path, autosave_dir)
    }

    /// Construct the application with explicit preferences and recovery paths.
    pub fn with_paths(
        options: StartupOptions,
        prefs_path: Option<PathBuf>,
        autosave_dir: Option<PathBuf>,
    ) -> Self {
        let mut preferences = prefs_path
            .as_deref()
            .map_or_else(Preferences::default, load_preferences);
        preferences.page_setup = preferences.page_setup.sanitized();
        preferences.prune_missing_recent();
        let blank = Self::blank_document(&preferences.page_setup);
        let editor = EditorSession::from_worksheet(&blank.worksheet);
        let mut evaluator = IncrementalEngine::new();
        let sheet =
            WorksheetView::from_worksheet_with_engine(&blank.worksheet, &editor, &mut evaluator);
        let mut app = Self {
            document: blank,
            sheet,
            model: ViewportModel::new(),
            preferences,
            prefs_path,
            autosave_dir,
            status_error: None,
            status_notice: None,
            export_path_override: None,
            last_title: String::new(),
            last_canvas_size: Vec2::new(800.0, 600.0),
            editor,
            struct_editor: None,
            struct_select_all: false,
            active_slot_map: None,
            ribbon_state: RibbonState::default(),
            display_units: HashMap::new(),
            evaluator,
            last_sheet_revision: 0,
            last_sheet_active: None,
            last_structure_revision: 0,
            structure_revision: 0,
            active_geometry: None,
            active_text_geometry: None,
            active_rich_geometry: None,
            drag_selection_anchor: None,
            rich_drag_anchor: None,
            find_open: false,
            find_text: String::new(),
            find_replace_text: String::new(),
            find_options: FindOptions::default(),
            find_state: FindReplaceState::new(),
            find_field_focus: None,
            find_field_focused: false,
            find_status_message: None,
            find_last_revision: u64::MAX,
            find_last_structure_revision: u64::MAX,
            hyperlink_dialog: None,
            history: DocumentHistory::default(),
            placement: None,
            insertion: None,
            current_page: 0,
            region_drag: None,
            resize_drag: None,
            plot3d_drag: None,
            marquee: None,
            workspace: WorkspaceTabs::default(),
            header_footer_editor: None,
            header_footer_before: None,
            table_editor: None,
            error_trace: ErrorTrace::new(),
            recovery_pending: Vec::new(),
            last_autosave_ms: 0,
            page_setup_dialog: None,
            display_dialog: None,
            shortcuts_dialog_open: false,
            about_dialog_open: false,
            dialog_focus_pending: false,
            art: Art::default(),
            splash: Splash::Off,
            fonts_installed: false,
            last_applied_theme: None,
            last_applied_reduce_motion: None,
            focus_is_canvas: true,
            pending_region_focus: None,
            last_focused_region: None,
            plot_field_edit: None,
            plot_active_trace: 0,
            plot_crosshair: true,
            plot_hover: None,
            matrix_picker_rows: 2,
            matrix_picker_cols: 2,
            active_label: IdentifierLabel::Auto,
            functions_browser: FunctionBrowser::new(),
            functions_browser_focus_pending: false,
            control_edit_before: None,
            pending_canvas_text: String::new(),
            last_pointer_doc_point: None,
            surrender_region_focus: None,
            prune_empty_region_on_exit: None,
            region_clipboard: Vec::new(),
            region_clipboard_summary: String::new(),
        };
        app.model.view = ViewState::new(app.preferences.zoom, DEFAULT_PAN);
        app.last_sheet_revision = app.editor.revision();
        let initial_state = app.build_workspace_tab(1, app.document.clone());
        app.workspace = WorkspaceTabs::new(initial_state);
        if let Some(dir) = &app.autosave_dir {
            app.recovery_pending = list_recovery_snapshots(dir);
        }
        if let Some(path) = options.open {
            app.open_path(path);
        }
        app
    }

    fn build_workspace_tab(&self, id: u64, document: Document) -> WorkspaceTab {
        let editor = EditorSession::from_worksheet(&document.worksheet);
        let mut evaluator = IncrementalEngine::new();
        evaluator.set_calculation_settings(document.worksheet.calculation);
        let base_dir = controls::worksheet_base_dir(document.path.as_deref());
        evaluator.set_io_policy(Some(controls::worksheet_io_policy(
            document.path.as_deref(),
        )));
        let display_units: HashMap<u64, String> = HashMap::new();
        let mut options = self.ribbon_state.to_format_options();
        options.show_units = document.worksheet.settings.show_units;
        let margins = self.effective_margins();
        let auto = document.worksheet.calculation.auto_recalculate;
        let sheet = WorksheetView::from_worksheet_with_engine_config_and_base(
            &document.worksheet,
            &editor,
            &mut evaluator,
            &options,
            &display_units,
            margins,
            auto,
            Some(&base_dir),
        );
        let mut view = ViewportModel::new();
        view.view = ViewState::new(self.preferences.zoom, DEFAULT_PAN);
        WorkspaceTab {
            id,
            document,
            editor,
            evaluator,
            view,
            history: DocumentHistory::default(),
            sheet,
            display_units,
            current_page: 0,
        }
    }

    fn current_tab_state(&self) -> WorkspaceTab {
        WorkspaceTab {
            id: self.workspace.active().map_or(1, |tab| tab.id),
            document: self.document.clone(),
            editor: self.editor.clone(),
            evaluator: self.evaluator.clone(),
            view: self.model.clone(),
            history: self.history.clone(),
            sheet: self.sheet.clone(),
            display_units: self.display_units.clone(),
            current_page: self.current_page,
        }
    }

    fn store_active_tab(&mut self) {
        if self.workspace.is_empty() {
            return;
        }
        self.commit_control_undo();
        let state = self.current_tab_state();
        self.workspace.replace_active(state);
    }

    fn load_tab_state(&mut self, state: WorkspaceTab) {
        self.document = state.document;
        self.editor = state.editor;
        self.evaluator = state.evaluator;
        self.model = state.view;
        self.history = state.history;
        self.sheet = state.sheet;
        self.display_units = state.display_units;
        self.current_page = state
            .current_page
            .min(self.document.worksheet.pages.len().saturating_sub(1));
        self.struct_editor = None;
        self.struct_select_all = false;
        self.active_slot_map = None;
        self.drag_selection_anchor = None;
        self.region_drag = None;
        self.resize_drag = None;
        self.marquee = None;
        self.placement = None;
        self.insertion = None;
        self.active_geometry = None;
        self.active_text_geometry = None;
        self.header_footer_editor = None;
        self.header_footer_before = None;
        self.table_editor = None;
        self.structure_revision = self.structure_revision.wrapping_add(1);
        self.last_structure_revision = self.structure_revision;
        self.last_sheet_revision = self.editor.revision();
        self.last_sheet_active = self.editor.active_region();
        self.pending_region_focus = None;
        self.last_focused_region = None;
        self.last_title.clear();
        self.status_error = None;
        self.status_notice = None;
        self.control_edit_before = None;
    }

    /// Number of open document tabs.
    pub fn tab_count(&self) -> usize {
        self.workspace.len()
    }

    /// Active zero-based document tab index.
    pub fn active_tab_index(&self) -> usize {
        self.workspace.active_index()
    }

    /// Open worksheet title (without dirty marker) for one tab.
    pub fn tab_title(&self, index: usize) -> Option<String> {
        if index == self.workspace.active_index() && !self.workspace.is_empty() {
            Some(self.document.display_name())
        } else {
            self.workspace.tab(index).map(WorkspaceTab::title)
        }
    }

    /// Switch to an existing document tab, preserving independent state.
    pub fn switch_to_tab(&mut self, index: usize) -> bool {
        if index >= self.workspace.len() || index == self.workspace.active_index() {
            return false;
        }
        self.finish_editing();
        self.flush_editor_journal();
        self.store_active_tab();
        if self.workspace.set_active(index)
            && let Some(state) = self.workspace.active().cloned()
        {
            self.load_tab_state(state);
            return true;
        }
        false
    }

    /// Switch to the next document tab (wrapping), if more than one is open.
    pub fn next_tab(&mut self) -> bool {
        if self.workspace.len() <= 1 {
            return false;
        }
        let next = (self.workspace.active_index() + 1) % self.workspace.len();
        self.switch_to_tab(next)
    }

    /// Switch to the previous document tab (wrapping), if more than one is open.
    pub fn previous_tab(&mut self) -> bool {
        if self.workspace.len() <= 1 {
            return false;
        }
        let active = self.workspace.active_index();
        let previous = if active == 0 {
            self.workspace.len() - 1
        } else {
            active - 1
        };
        self.switch_to_tab(previous)
    }

    /// Open a new blank worksheet tab.
    pub fn new_tab(&mut self) -> u64 {
        self.finish_editing();
        self.flush_editor_journal();
        self.store_active_tab();
        let blank = Self::blank_document(&self.preferences.page_setup);
        let id = self.workspace.allocate_id();
        let state = self.build_workspace_tab(id, blank);
        self.workspace.push_tab(state.clone(), true);
        self.load_tab_state(state);
        self.ribbon_state
            .set_precision(self.document.worksheet.settings.precision as usize);
        self.status_error = None;
        self.status_notice = None;
        id
    }

    fn open_document_in_new_tab(&mut self, document: Document) {
        self.finish_editing();
        self.flush_editor_journal();
        self.store_active_tab();
        let id = self.workspace.allocate_id();
        let state = self.build_workspace_tab(id, document);
        self.workspace.push_tab(state.clone(), true);
        self.load_tab_state(state);
        self.ribbon_state
            .set_precision(self.document.worksheet.settings.precision as usize);
    }

    fn ensure_workspace_not_empty(&mut self) {
        if self.workspace.is_empty() {
            let blank = Self::blank_document(&self.preferences.page_setup);
            let id = 1;
            let state = self.build_workspace_tab(id, blank);
            self.workspace.push_tab(state.clone(), true);
            self.load_tab_state(state);
            self.ribbon_state
                .set_precision(self.document.worksheet.settings.precision as usize);
        }
    }

    fn handle_close_outcome(&mut self, outcome: CloseOutcome) {
        match outcome {
            CloseOutcome::Closed { .. } => {
                if self.workspace.is_empty() {
                    self.ensure_workspace_not_empty();
                } else if let Some(state) = self.workspace.active().cloned() {
                    self.load_tab_state(state);
                    self.ribbon_state
                        .set_precision(self.document.worksheet.settings.precision as usize);
                }
            }
            CloseOutcome::NeedsConfirmation { .. } | CloseOutcome::OutOfRange => {}
        }
    }

    /// Request closing one document tab (prompts when dirty).
    pub fn request_close_tab(&mut self, index: usize) -> bool {
        if index >= self.workspace.len() {
            return false;
        }
        self.finish_editing();
        self.flush_editor_journal();
        self.store_active_tab();
        let outcome = self.workspace.request_close(index);
        let closed = matches!(outcome, CloseOutcome::Closed { .. });
        self.handle_close_outcome(outcome);
        closed
    }

    /// Request closing the active tab (`Ctrl+W`).
    pub fn request_close_active_tab(&mut self) -> bool {
        self.request_close_tab(self.workspace.active_index())
    }

    /// Whether the dirty-tab close confirmation modal is open.
    pub fn close_tab_dialog_open(&self) -> bool {
        self.workspace.pending_close().is_some()
    }

    /// Save the pending dirty tab and close it if saving succeeds.
    pub fn confirm_close_pending_save(&mut self) -> bool {
        let Some(pending) = self.workspace.pending_close().cloned() else {
            return false;
        };
        if pending.index != self.workspace.active_index() {
            self.store_active_tab();
            if !self.workspace.set_active_keep_pending(pending.index) {
                return false;
            }
            if let Some(state) = self.workspace.active().cloned() {
                self.load_tab_state(state);
            }
        }
        if !self.save() {
            return false;
        }
        self.store_active_tab();
        let outcome = self.workspace.confirm_pending_close();
        if let Some(outcome) = outcome {
            self.handle_close_outcome(outcome);
            true
        } else {
            false
        }
    }

    /// Discard unsaved changes and close the pending tab.
    pub fn confirm_close_pending_discard(&mut self) -> bool {
        let outcome = self.workspace.confirm_pending_close();
        if let Some(outcome) = outcome {
            self.handle_close_outcome(outcome);
            true
        } else {
            false
        }
    }

    /// Cancel the dirty-tab close confirmation modal.
    pub fn cancel_close_pending(&mut self) -> bool {
        self.workspace.cancel_pending_close()
    }

    fn blank_document(setup: &PageSetup) -> Document {
        let mut document = Document::new_blank();
        if let Some(page) = document.worksheet.pages.first_mut() {
            *page = setup.page();
        }
        document
    }

    /// Current open document.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Current view model (zoom/pan and selection).
    pub fn view_model(&self) -> &ViewportModel {
        &self.model
    }

    /// Current display model for the open worksheet.
    pub fn sheet(&self) -> &WorksheetView {
        &self.sheet
    }

    /// Current editing session (sources, history, parse state).
    pub fn editor(&self) -> &EditorSession {
        &self.editor
    }

    /// Mutable editing session, for programmatic updates and tests.
    pub fn editor_mut(&mut self) -> &mut EditorSession {
        &mut self.editor
    }

    /// Active 2D structural math editor when a math region is being edited.
    pub fn struct_editor(&self) -> Option<&StructEditor> {
        let active = self.editor.active_region()?;
        self.struct_editor
            .as_ref()
            .filter(|(id, _)| *id == active)
            .map(|(_, se)| se)
    }

    /// Region currently in edit mode, if any.
    pub fn editing_region(&self) -> Option<u64> {
        self.editor.active_region()
    }

    /// Persistent incremental evaluation engine for the open document.
    pub fn evaluator(&self) -> &IncrementalEngine {
        &self.evaluator
    }

    /// Active plot region id: the selected plot when one is selected,
    /// otherwise the last plot in worksheet reading order.
    pub fn active_plot_region_id(&self) -> Option<u64> {
        if let Some(id) = self.model.selected_region
            && self
                .document
                .worksheet
                .region(id)
                .is_some_and(|region| matches!(region.kind, mathcrab_document::RegionKind::Plot(_)))
        {
            return Some(id);
        }
        self.document
            .worksheet
            .in_reading_order()
            .iter()
            .rev()
            .find_map(|region| {
                matches!(region.kind, mathcrab_document::RegionKind::Plot(_)).then_some(region.id)
            })
    }

    /// Load the full ribbon snapshot for the active plot region, if any.
    fn active_plot_info(&self) -> Option<PlotRibbonInfo> {
        let plot_id = self.active_plot_region_id()?;
        let region = self.document.worksheet.region(plot_id)?;
        let mathcrab_document::RegionKind::Plot(plot) = &region.kind else {
            return None;
        };
        let active_trace = self
            .plot_active_trace
            .min(plot.plot.traces.len().saturating_sub(1));
        let trace = plot.plot.traces.get(active_trace);
        let default_trace = mathcrab_plot::TraceSpec::default();
        let trace = trace.unwrap_or(&default_trace);
        let x_scale = plot
            .plot
            .x_axes
            .first()
            .map_or(AxisScale::Linear, |axis| axis.scale);
        let y_scale = plot
            .plot
            .y_axes
            .first()
            .map_or(AxisScale::Linear, |axis| axis.scale);
        let boxed = plot
            .plot
            .x_axes
            .first()
            .map_or(AxisStyle::Boxed, |axis| axis.axis_style)
            == AxisStyle::Boxed
            && plot
                .plot
                .y_axes
                .first()
                .map_or(AxisStyle::Boxed, |axis| axis.axis_style)
                == AxisStyle::Boxed;
        let contour = plot.plot.contour.clone().unwrap_or_default();
        let plot3d = plot.plot.plot3d.clone().unwrap_or_default();
        Some(PlotRibbonInfo {
            kind: plot.plot.kind,
            trace_count: plot.plot.traces.len(),
            active_trace,
            trace_style: trace.style,
            line_style: trace.line_style,
            thickness: trace.thickness as f32,
            symbol: trace.symbol,
            color: trace.color,
            log_x: x_scale == AxisScale::Log10,
            log_y: y_scale == AxisScale::Log10,
            boxed,
            gridlines_x: plot.plot.gridlines.x,
            gridlines_y: plot.plot.gridlines.y,
            marker_count: plot.plot.markers.len(),
            legend_visible: plot.plot.legend.visible,
            show_axis_expressions: plot.show_axis_expressions,
            equal_scale: plot.equal_scale,
            contour_filled: contour.filled,
            contour_labels: contour.show_labels,
            contour_colorbar: contour.show_colorbar,
            plot3d_wireframe: plot3d.wireframe,
            plot3d_surface_fill: plot3d.surface_fill,
            plot3d_use_colormap: plot3d.use_colormap,
            plot3d_colormap: plot3d.colormap,
            plot3d_perspective: plot3d.projection == PlotProjection::Perspective,
            plot3d_colorbar: plot3d.show_colorbar,
        })
    }

    /// Select the active trace index used by the Plots Ribbon trace actions.
    pub fn select_plot_trace(&mut self, index: usize) {
        let count = self
            .active_plot_region_id()
            .and_then(|id| self.document.worksheet.region(id))
            .and_then(|region| match &region.kind {
                mathcrab_document::RegionKind::Plot(plot) => Some(plot.plot.traces.len()),
                _ => None,
            })
            .unwrap_or(0);
        self.plot_active_trace = index.min(count.saturating_sub(1));
    }

    /// Zero-based active trace index clamped to the active plot's trace list.
    pub fn active_plot_trace(&self) -> usize {
        let Some(plot_id) = self.active_plot_region_id() else {
            return 0;
        };
        let trace_count = self
            .document
            .worksheet
            .region(plot_id)
            .and_then(|region| match &region.kind {
                mathcrab_document::RegionKind::Plot(plot) => Some(plot.plot.traces.len()),
                _ => None,
            })
            .unwrap_or(0);
        self.plot_active_trace.min(trace_count.saturating_sub(1))
    }

    /// Currently edited inline plot field `(region_id, field_id)`, if any.
    pub fn plot_field_editing(&self) -> Option<(u64, PlotFieldId)> {
        self.plot_field_edit
            .as_ref()
            .map(|edit| (edit.region_id, edit.field))
    }

    /// Whether the hover coordinate crosshair readout is enabled.
    pub fn plot_crosshair_enabled(&self) -> bool {
        self.plot_crosshair
    }

    /// Latest hover coordinate readout and plot region id, if hovering a plot.
    pub fn plot_hover(&self) -> Option<(u64, &PlotHover)> {
        self.plot_hover.as_ref().map(|(id, hover)| (*id, hover))
    }

    fn plot_field_at_doc(&self, doc_point: Point) -> Option<(u64, PlotFieldId)> {
        let hit = self.sheet.hit_test(doc_point)?;
        let region = self.sheet.regions.iter().find(|region| region.id == hit)?;
        let RegionDisplayKind::Plot { plot, render } = &region.kind else {
            return None;
        };
        if !plot.show_axis_expressions {
            return None;
        }
        let page_origin = self.sheet.page_origin(region.page);
        let content_origin = Point {
            x: page_origin.x + region.pos.x + REGION_PADDING,
            y: page_origin.y + region.pos.y + REGION_PADDING,
        };
        let local = Point {
            x: doc_point.x - content_origin.x,
            y: doc_point.y - content_origin.y,
        };
        let selected = self.model.selected_region == Some(region.id)
            || self
                .plot_field_edit
                .as_ref()
                .is_some_and(|edit| edit.region_id == region.id);
        let picked = plot_ui::pick_field(render, local)?;
        render
            .fields
            .iter()
            .find(|field| field.id == picked && plot_ui::field_is_visible(field, selected))
            .map(|field| (region.id, field.id))
    }

    /// Active 3D plot region whose rendered scene area contains `doc_point`.
    fn plot3d_hit_at_doc(&self, doc_point: Point) -> Option<u64> {
        let hit = self.sheet.hit_test(doc_point)?;
        let region = self.sheet.regions.iter().find(|region| region.id == hit)?;
        let RegionDisplayKind::Plot { plot, render } = &region.kind else {
            return None;
        };
        if plot.plot.kind != PlotKind::Plot3D {
            return None;
        }
        let page_origin = self.sheet.page_origin(region.page);
        let content_origin = Point {
            x: page_origin.x + region.pos.x + REGION_PADDING,
            y: page_origin.y + region.pos.y + REGION_PADDING,
        };
        let local = Point {
            x: doc_point.x - content_origin.x,
            y: doc_point.y - content_origin.y,
        };
        plot_ui::plot_scene_contains(render, local).then_some(region.id)
    }

    /// Current preferences.
    pub fn preferences(&self) -> &Preferences {
        &self.preferences
    }

    /// Latest open/drop status error, if any.
    pub fn status_error(&self) -> Option<&str> {
        self.status_error.as_deref()
    }

    /// Latest non-error status notice (for example a completed PDF export).
    pub fn status_notice(&self) -> Option<&str> {
        self.status_notice.as_deref()
    }

    /// Override the target path used by the interactive Export PDF action.
    ///
    /// When set, [`Self::export_pdf_with_dialog`] and the toolbar/shortcut
    /// export actions write to this path instead of opening a native save
    /// dialog, which makes export flows testable headlessly. Pass `None` to
    /// restore the normal `rfd` save dialog.
    pub fn set_export_path_override(&mut self, path: Option<PathBuf>) {
        self.export_path_override = path;
    }

    /// Current active page index for navigation and placement.
    pub fn current_page(&self) -> usize {
        self.current_page
    }

    /// Number of pages in the open worksheet.
    pub fn page_count(&self) -> usize {
        self.document.worksheet.pages.len()
    }

    /// Screen-reader-friendly summary of document, page, selection, evaluation
    /// and view state.
    pub fn accessible_summary(&self) -> String {
        let dirty = if self.document.dirty {
            " (unsaved changes)"
        } else {
            ""
        };
        let selection = match self.model.selected_region {
            Some(id) => match self.editor.active_region() {
                Some(active) if active == id => format!("Editing region {id}"),
                _ => format!("Region {id} selected"),
            },
            None => "No region selected".to_string(),
        };
        let summary = self.sheet.state_summary();
        let zoom = self.model.view.zoom() * 100.0;
        format!(
            "{}{dirty}; page {} of {}; {}; {}; {selection}; evaluation: {} ok, {} stale, {} pending, {} error(s); zoom {:.0}%{}",
            self.document.display_name(),
            self.current_page.min(self.page_count().saturating_sub(1)) + 1,
            self.page_count(),
            self.preferences.page_setup.summary(),
            self.document
                .worksheet
                .pages
                .get(self.current_page)
                .map_or_else(
                    || self.preferences.page_setup.summary(),
                    |page| format!("{:.0} × {:.0} pt page", page.width, page.height)
                ),
            summary.ok,
            summary.stale,
            summary.pending,
            summary.errors,
            zoom,
            self.placement
                .map(|tool| format!("; {}", tool.placement_hint()))
                .unwrap_or_default()
        )
    }

    /// Whether the current worksheet is an untouched single-page blank.
    fn document_is_pristine_blank(&self) -> bool {
        self.document.path.is_none()
            && !self.document.dirty
            && self.document.worksheet.regions().is_empty()
            && self.document.worksheet.pages.len() == 1
            && !self.editor.dirty()
    }

    /// Update persisted page setup preferences and optionally apply them to
    /// the current document pages.
    ///
    /// A pristine untitled blank worksheet adopts the new page geometry
    /// immediately without becoming dirty. Existing source documents keep
    /// their original page geometry unless `apply_to_existing_pages` is true,
    /// in which case every page changes as one structural undo transaction.
    /// Returns `true` when the current document pages changed.
    pub fn update_page_setup(&mut self, setup: PageSetup, apply_to_existing_pages: bool) -> bool {
        let setup = setup.sanitized();
        self.preferences.page_setup = setup;
        self.persist_preferences();
        let pristine = self.document_is_pristine_blank();
        if pristine {
            let current = self.document.worksheet.pages[0];
            if setup.matches_page(&current) {
                return false;
            }
            setup.apply_to_worksheet_pages(&mut self.document.worksheet);
            self.structure_revision = self.structure_revision.wrapping_add(1);
            self.sync_sheet_if_needed();
            return true;
        }
        if !apply_to_existing_pages {
            return false;
        }
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let old_pages = self.document.worksheet.pages.clone();
        let old_margins = self.document.worksheet.page_margins;
        setup.apply_to_worksheet_pages(&mut self.document.worksheet);
        if self.document.worksheet.page_margins.is_some() {
            self.document.worksheet.page_margins = Some(mathcrab_document::PageMargins {
                left: setup.margins.left,
                top: setup.margins.top,
                right: setup.margins.right,
                bottom: setup.margins.bottom,
            });
        }
        if self.document.worksheet.pages == old_pages
            && self.document.worksheet.page_margins == old_margins
        {
            return false;
        }
        self.finish_structural("page setup", before)
    }

    /// Open the page-setup dialog with a draft of the current preferences.
    pub fn open_page_setup_dialog(&mut self) {
        self.finish_editing();
        self.page_setup_dialog = Some(self.preferences.page_setup.sanitized());
        self.display_dialog = None;
        self.shortcuts_dialog_open = false;
        self.about_dialog_open = false;
        self.dialog_focus_pending = true;
    }

    /// Open the display-preferences dialog with a draft of current settings.
    pub fn open_display_dialog(&mut self) {
        self.finish_editing();
        self.display_dialog = Some(DisplaySettingsDraft {
            theme: self.preferences.theme,
            reduce_motion: self.preferences.reduce_motion,
            show_grid: self.preferences.show_grid,
        });
        self.page_setup_dialog = None;
        self.shortcuts_dialog_open = false;
        self.about_dialog_open = false;
        self.dialog_focus_pending = true;
    }

    /// Open the keyboard-shortcuts help dialog.
    pub fn open_shortcuts_dialog(&mut self) {
        self.finish_editing();
        self.shortcuts_dialog_open = true;
        self.about_dialog_open = false;
        self.page_setup_dialog = None;
        self.display_dialog = None;
        self.dialog_focus_pending = true;
    }

    /// Open the About dialog (artwork, version, licence).
    pub fn open_about_dialog(&mut self) {
        self.finish_editing();
        self.close_dialogs();
        self.about_dialog_open = true;
        self.dialog_focus_pending = true;
    }

    /// Close any open modal dialog without applying changes.
    pub fn close_dialogs(&mut self) {
        self.page_setup_dialog = None;
        self.display_dialog = None;
        self.shortcuts_dialog_open = false;
        self.about_dialog_open = false;
        self.header_footer_editor = None;
        self.header_footer_before = None;
        self.table_editor = None;
        self.workspace.cancel_pending_close();
        self.dialog_focus_pending = false;
        self.hyperlink_dialog = None;
    }

    /// Whether the page-setup modal is currently open.
    pub fn page_setup_dialog_open(&self) -> bool {
        self.page_setup_dialog.is_some()
    }

    /// Whether the display-preferences modal is currently open.
    pub fn display_dialog_open(&self) -> bool {
        self.display_dialog.is_some()
    }

    /// Whether the keyboard-shortcuts modal is currently open.
    pub fn shortcuts_dialog_open(&self) -> bool {
        self.shortcuts_dialog_open
    }

    fn any_dialog_open(&self) -> bool {
        self.page_setup_dialog.is_some()
            || self.display_dialog.is_some()
            || self.shortcuts_dialog_open
            || self.about_dialog_open
            || self.hyperlink_dialog.is_some()
            || self.header_footer_editor.is_some()
            || self.table_editor.is_some()
            || self.workspace.pending_close().is_some()
    }

    /// Whether the header/footer editor is open.
    pub fn header_footer_editor_open(&self) -> bool {
        self.header_footer_editor.is_some()
    }

    /// Whether the input-table editor is open.
    pub fn table_editor_open(&self) -> bool {
        self.table_editor.is_some()
    }

    /// Active placement tool, if waiting for a canvas click.
    pub fn placement_tool(&self) -> Option<RegionTool> {
        self.placement
    }

    /// Whether app-level undo is available.
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Whether app-level redo is available.
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Pending autosave recovery snapshots awaiting restore/discard.
    pub fn pending_recovery(&self) -> &[RecoverySnapshot] {
        &self.recovery_pending
    }

    /// Perform one app-level undo transaction (structural or source edit).
    pub fn undo(&mut self) -> bool {
        self.perform_undo()
    }

    /// Perform one app-level redo transaction.
    pub fn redo(&mut self) -> bool {
        self.perform_redo()
    }

    /// Select a region by id and make its page current.
    pub fn select_region(&mut self, region_id: u64) -> bool {
        if document_regions::find_region(&self.document.worksheet, region_id).is_none() {
            return false;
        }
        self.model.set_selection(Some(region_id));
        if let Some(page) = self
            .sheet
            .regions
            .iter()
            .find(|region| region.id == region_id)
            .map(|region| region.page)
            .or_else(|| {
                document_regions::top_level_region_id(&self.document.worksheet, region_id)
                    .and_then(|id| self.document.worksheet.region_page(id))
            })
        {
            self.current_page = page;
        }
        true
    }

    /// Replace the selection with multiple region ids (programmatic multi-select).
    pub fn select_regions(&mut self, ids: impl IntoIterator<Item = u64>) -> bool {
        let ids: Vec<u64> = ids.into_iter().collect();
        if ids.is_empty() {
            self.model.clear_selection();
            return false;
        }
        let valid: Vec<u64> = ids
            .into_iter()
            .filter(|id| document_regions::find_region(&self.document.worksheet, *id).is_some())
            .collect();
        if valid.is_empty() {
            return false;
        }
        self.model.set_selection_many(valid.iter().copied());
        if let Some(id) = self.model.selected_region
            && let Some(page) = self
                .sheet
                .regions
                .iter()
                .find(|region| region.id == id)
                .map(|region| region.page)
                .or_else(|| self.sheet.document_region(id).map(|region| region.page))
        {
            self.current_page = page;
        }
        true
    }

    /// Resize an image region by `(dw, dh)` points, preserving aspect ratio.
    pub fn resize_image_region(&mut self, id: u64, dw: f32, dh: f32) -> bool {
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        if !document_regions::resize_image_by(&mut self.document.worksheet, id, dw, dh) {
            return false;
        }
        self.finish_structural("resize image", before)
    }

    /// Begin editing the currently selected region (math or text).
    pub fn edit_selected(&mut self) -> bool {
        self.start_editing_selected()
    }

    /// Refresh derived display/evaluation state after programmatic edits.
    pub fn refresh_sheet(&mut self) {
        self.sync_sheet_if_needed();
    }

    fn apply_loaded_document(&mut self, document: Document) {
        self.document = document;
        self.display_units.clear();
        self.ribbon_state
            .set_precision(self.document.worksheet.settings.precision as usize);
        self.editor.reset_for_worksheet(&self.document.worksheet);
        self.evaluator.reset();
        self.evaluator
            .set_calculation_settings(self.document.worksheet.calculation);
        let base_dir = controls::worksheet_base_dir(self.document.path.as_deref());
        self.evaluator
            .set_io_policy(Some(controls::worksheet_io_policy(
                self.document.path.as_deref(),
            )));
        let opts = self.effective_format_options();
        let auto = self.document.worksheet.calculation.auto_recalculate;
        let margins = self.effective_margins();
        self.sheet = WorksheetView::from_worksheet_with_engine_config_and_base(
            &self.document.worksheet,
            &self.editor,
            &mut self.evaluator,
            &opts,
            &self.display_units,
            margins,
            auto,
            Some(&base_dir),
        );
        self.model.clear_selection();
        self.model.view = ViewState::new(self.preferences.zoom, DEFAULT_PAN);
        self.current_page = 0;
        self.placement = None;
        self.insertion = None;
        self.active_geometry = None;
        self.active_text_geometry = None;
        self.active_rich_geometry = None;
        self.struct_editor = None;
        self.struct_select_all = false;
        self.active_slot_map = None;
        self.drag_selection_anchor = None;
        self.rich_drag_anchor = None;
        self.region_drag = None;
        self.resize_drag = None;
        self.plot3d_drag = None;
        self.marquee = None;
        self.header_footer_editor = None;
        self.header_footer_before = None;
        self.table_editor = None;
        self.plot_field_edit = None;
        self.plot_hover = None;
        self.plot_active_trace = 0;
        self.history.clear();
        self.structure_revision = self.structure_revision.wrapping_add(1);
        self.last_structure_revision = self.structure_revision;
        self.last_sheet_revision = self.editor.revision();
        self.last_sheet_active = None;
        self.control_edit_before = None;
        self.pending_canvas_text.clear();
        self.last_pointer_doc_point = None;
        self.surrender_region_focus = None;
        self.prune_empty_region_on_exit = None;
        self.last_title.clear();
        self.last_autosave_ms = 0;
        self.status_notice = None;
        self.page_setup_dialog = None;
        self.display_dialog = None;
        self.shortcuts_dialog_open = false;
        self.dialog_focus_pending = false;
        self.focus_is_canvas = true;
        self.pending_region_focus = None;
        self.last_focused_region = None;
        self.find_open = false;
        self.find_field_focus = None;
        self.find_field_focused = false;
        self.find_state = FindReplaceState::new();
        self.find_text.clear();
        self.find_replace_text.clear();
        self.find_status_message = None;
        self.find_last_revision = u64::MAX;
        self.find_last_structure_revision = u64::MAX;
        self.hyperlink_dialog = None;
        if !self.workspace.is_empty() {
            let state = self.current_tab_state();
            self.workspace.replace_active(state);
        }
    }

    /// Open a `.mcrab` path, keeping the previous document on failure.
    ///
    /// Returns `true` when the document loaded; errors are stored in
    /// [`Self::status_error`] for the status bar instead of panicking.
    pub fn open_path(&mut self, path: impl AsRef<Path>) -> bool {
        let path = path.as_ref();
        match load_document(path) {
            Ok(document) => {
                let is_mcdx = path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("mcdx"));
                let warnings = document.warnings.clone();
                let region_count = document.worksheet.regions().len();
                if self.document_is_pristine_blank() {
                    self.apply_loaded_document(document);
                } else {
                    self.open_document_in_new_tab(document);
                }
                self.status_error = None;
                self.status_notice = if is_mcdx {
                    let mut notice = format!(
                        "Imported {} as an unsaved Mathcrab worksheet ({region_count} region(s))",
                        path.file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string())
                    );
                    if !warnings.is_empty() {
                        let _ = write!(
                            notice,
                            " with {} conversion warning(s): {}",
                            warnings.len(),
                            warnings[0]
                        );
                        if warnings.len() > 1 {
                            notice.push_str("; …");
                        }
                    }
                    notice.push_str(" — save as .mcrab to keep changes.");
                    Some(notice)
                } else {
                    None
                };
                self.preferences.add_recent(path);
                self.persist_preferences();
                true
            }
            Err(error) => {
                self.status_notice = None;
                self.status_error = Some(format!("Failed to open {}: {error}", path.display()));
                false
            }
        }
    }

    /// Handle a path dropped on the window.
    ///
    /// `.mcrab` and `.mcdx` files are opened; other extensions produce a clear
    /// error and leave the current document untouched.
    pub fn drop_path(&mut self, path: &Path) {
        let supported = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                extension.eq_ignore_ascii_case("mcrab") || extension.eq_ignore_ascii_case("mcdx")
            });
        if supported {
            self.open_path(path);
        } else {
            self.status_error = Some(format!(
                "Unsupported dropped file {}: expected a .mcrab or .mcdx worksheet",
                path.display()
            ));
        }
    }

    /// Create a new blank worksheet using the current page setup.
    ///
    /// An untouched pristine blank tab is reused; otherwise a new document tab
    /// is opened so existing work stays open.
    pub fn new_blank(&mut self) {
        let blank = Self::blank_document(&self.preferences.page_setup);
        if self.document_is_pristine_blank() && !self.workspace.is_empty() {
            self.apply_loaded_document(blank);
        } else {
            self.open_document_in_new_tab(blank);
        }
        self.status_error = None;
        self.status_notice = None;
    }

    /// Open the native file dialog and load the picked `.mcrab` or `.mcdx`
    /// file.
    ///
    /// The dialog blocks the UI thread; the document load itself is
    /// fail-closed and reports errors in the status bar.
    pub fn open_with_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Mathcrab or Mathcad worksheets", &["mcrab", "mcdx"])
            .pick_file()
        {
            self.open_path(path);
        }
    }

    /// Save the current document, prompting for a path when untitled.
    pub fn save(&mut self) -> bool {
        self.flush_editor_journal();
        match self.document.path.clone() {
            Some(path) => self.save_to_path(path),
            None => self.save_as_with_dialog(),
        }
    }

    /// Show the native Save As dialog and save when a path is chosen.
    pub fn save_as_with_dialog(&mut self) -> bool {
        let mut dialog = rfd::FileDialog::new()
            .add_filter("Mathcrab worksheet", &["mcrab"])
            .set_file_name(format!("{}.mcrab", self.document.display_name()));
        if let Some(path) = &self.document.path
            && let Some(parent) = path.parent()
        {
            dialog = dialog.set_directory(parent);
        }
        let Some(mut path) = dialog.save_file() else {
            return false;
        };
        if path.extension().is_none() {
            path.set_extension("mcrab");
        }
        self.save_to_path(path)
    }

    /// Save to an explicit path atomically using canonical `.mcrab` bytes.
    ///
    /// Live math sources are parsed back into ASTs before writing (see
    /// [`materialize_worksheet_for_save`]); failures leave the previous file
    /// and in-memory dirty state intact and report an error in the status bar.
    pub fn save_to_path(&mut self, path: impl AsRef<Path>) -> bool {
        let path = path.as_ref();
        let previous_path = self.document.path.clone();
        self.flush_editor_journal();
        let mut materialized =
            materialize_worksheet_for_save(&self.document.worksheet, &self.editor);
        let removed_solve_children =
            crate::domain::materialize_solve_block_sources(&mut materialized, &self.editor);
        match save_worksheet_atomic(path, &materialized) {
            Ok(()) => {
                self.document.worksheet = materialized;
                for removed in &removed_solve_children {
                    self.editor.remove_region_source(*removed);
                }
                if self
                    .struct_editor
                    .as_ref()
                    .is_some_and(|(region_id, _)| removed_solve_children.contains(region_id))
                {
                    self.struct_editor = None;
                    self.struct_select_all = false;
                    self.active_slot_map = None;
                }
                self.document.path = Some(path.to_path_buf());
                self.document.dirty = false;
                self.editor.mark_clean();
                self.history.break_coalescing();
                if let Some(dir) = &self.autosave_dir {
                    let _ = remove_recovery_for(dir, previous_path.as_deref());
                    if previous_path.as_deref() != Some(path) {
                        let _ = remove_recovery_for(dir, Some(path));
                    }
                }
                self.recovery_pending.retain(|snapshot| {
                    let original = snapshot.original_path.as_deref();
                    original != previous_path.as_deref() && original != Some(path)
                });
                self.preferences.add_recent(path);
                self.persist_preferences();
                self.status_error = None;
                self.status_notice = None;
                self.structure_revision = self.structure_revision.wrapping_add(1);
                self.sync_sheet_if_needed();
                self.store_active_tab();
                true
            }
            Err(error) => {
                self.status_notice = None;
                self.status_error = Some(format!("Failed to save {}: {error}", path.display()));
                false
            }
        }
    }

    /// Effective page margins: margins stored on the worksheet take precedence
    /// over the application page-setup preference.
    fn effective_margins(&self) -> Margins {
        self.effective_margins_for(&self.document.worksheet)
    }

    fn effective_margins_for(&self, worksheet: &mathcrab_document::Worksheet) -> Margins {
        if let Some(margins) = worksheet.page_margins {
            let page = worksheet.pages.first().copied().unwrap_or_default();
            Margins {
                top: margins.top,
                right: margins.right,
                bottom: margins.bottom,
                left: margins.left,
            }
            .sanitized_for(page.width, page.height)
        } else {
            self.preferences.page_setup.margins.sanitized()
        }
    }

    /// Page setup used for PDF export: document pages and worksheet margins
    /// for imported documents, or the persisted page setup otherwise.
    fn effective_export_page_setup(&self) -> Option<PageSetup> {
        let worksheet = &self.document.worksheet;
        if worksheet.page_margins.is_none() {
            return Some(self.preferences.page_setup);
        }
        let page = worksheet.pages.first().copied().unwrap_or_default();
        if !page.width.is_finite() || !page.height.is_finite() {
            return None;
        }
        let (short, long) = if page.width <= page.height {
            (page.width, page.height)
        } else {
            (page.height, page.width)
        };
        let size = if (short - PageSize::Letter.portrait_dimensions_pt().0).abs() < 1.0
            && (long - PageSize::Letter.portrait_dimensions_pt().1).abs() < 1.0
        {
            PageSize::Letter
        } else if (short - PageSize::A4.portrait_dimensions_pt().0).abs() < 1.0
            && (long - PageSize::A4.portrait_dimensions_pt().1).abs() < 1.0
        {
            PageSize::A4
        } else {
            return None;
        };
        let orientation = if page.width > page.height {
            PageOrientation::Landscape
        } else {
            PageOrientation::Portrait
        };
        Some(PageSetup {
            size,
            orientation,
            margins: self.effective_margins(),
        })
    }

    fn export_context(&self) -> crate::export::ExportContext {
        crate::export::ExportContext {
            file_name: page_presentation::file_name_display(
                self.document.path.as_deref(),
                &self.document.worksheet.title,
            ),
            file_path: page_presentation::file_path_display(self.document.path.as_deref()),
            saved_date: page_presentation::saved_date_for_path(self.document.path.as_deref()),
        }
    }

    fn pdf_export_context(&self) -> HeaderFooterExportContext {
        HeaderFooterExportContext {
            file_name: page_presentation::file_name_display(
                self.document.path.as_deref(),
                &self.document.worksheet.title,
            ),
            file_path: page_presentation::file_path_display(self.document.path.as_deref()),
            saved_date: page_presentation::saved_date_for_path(self.document.path.as_deref()),
            image_base_dir: self
                .document
                .path
                .as_deref()
                .and_then(Path::parent)
                .map(Path::to_path_buf),
            page_margins: Some(self.effective_margins()),
        }
    }

    /// Export the live worksheet to a vector PDF at `path` without dialogs.
    ///
    /// This is the headless/testable export command API: it syncs the live
    /// editor state into the display cache, serializes all requested pages
    /// through [`crate::export`] and writes atomically. Failures leave any
    /// previous file untouched and report an error in the status bar instead
    /// of panicking; success records a status notice with the page count.
    pub fn export_pdf_to_path(&mut self, path: impl AsRef<Path>, selection: PageSelection) -> bool {
        let path = path.as_ref();
        self.sync_sheet_if_needed();
        let context = self.pdf_export_context();
        let setup = self.effective_export_page_setup();
        match export_pdf_with_presentation_to_path(
            path,
            &self.document.worksheet.title,
            &self.document.worksheet.pages,
            &self.sheet.regions,
            &self.sheet.document_regions,
            &self.document.worksheet.header_footer,
            &context,
            selection,
            setup.as_ref(),
        ) {
            Ok(report) => {
                self.status_error = None;
                self.status_notice = Some(format!(
                    "Exported {} page(s) to {}",
                    report.page_count,
                    path.display()
                ));
                true
            }
            Err(error) => {
                self.status_notice = None;
                self.status_error = Some(format!(
                    "Failed to export PDF to {}: {error}",
                    path.display()
                ));
                false
            }
        }
    }

    /// Export the worksheet to PDF bytes using the current live display state.
    ///
    /// Primarily useful for tests and callers that want the bytes without
    /// touching the filesystem; failures are returned as [`crate::export::ExportError`].
    pub fn export_pdf_bytes(
        &mut self,
        selection: PageSelection,
    ) -> Result<Vec<u8>, crate::export::ExportError> {
        self.sync_sheet_if_needed();
        let context = self.pdf_export_context();
        let setup = self.effective_export_page_setup();
        export_pdf_with_presentation(
            &self.document.worksheet.title,
            &self.document.worksheet.pages,
            &self.sheet.regions,
            &self.sheet.document_regions,
            &self.document.worksheet.header_footer,
            &context,
            selection,
            setup.as_ref(),
        )
    }

    /// Export the live worksheet to a self-contained HTML document at `path`.
    pub fn export_html_to_path(&mut self, path: impl AsRef<Path>) -> bool {
        let path = path.as_ref();
        self.flush_editor_journal();
        let materialized = materialize_worksheet_for_save(&self.document.worksheet, &self.editor);
        let context = self.export_context();
        let html = worksheet_to_html_with_context(&materialized, &context);
        match write_bytes_atomic(path, html.as_bytes()) {
            Ok(()) => {
                self.status_error = None;
                self.status_notice = Some(format!("Exported HTML to {}", path.display()));
                true
            }
            Err(error) => {
                self.status_notice = None;
                self.status_error = Some(format!(
                    "Failed to export HTML to {}: {error}",
                    path.display()
                ));
                false
            }
        }
    }

    /// Export the live worksheet to an RTF document at `path`.
    pub fn export_rtf_to_path(&mut self, path: impl AsRef<Path>) -> bool {
        let path = path.as_ref();
        self.flush_editor_journal();
        let materialized = materialize_worksheet_for_save(&self.document.worksheet, &self.editor);
        let context = self.export_context();
        let rtf = worksheet_to_rtf_with_context(&materialized, &context);
        match write_bytes_atomic(path, rtf.as_bytes()) {
            Ok(()) => {
                self.status_error = None;
                self.status_notice = Some(format!("Exported RTF to {}", path.display()));
                true
            }
            Err(error) => {
                self.status_notice = None;
                self.status_error = Some(format!(
                    "Failed to export RTF to {}: {error}",
                    path.display()
                ));
                false
            }
        }
    }

    fn default_export_file_name_for(&self, extension: &str) -> String {
        let display = self.document.display_name();
        let stem = Path::new(&display)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .unwrap_or("worksheet");
        format!("{stem}.{extension}")
    }

    /// Show the native save dialog (or injected path override) and export HTML.
    pub fn export_html_with_dialog(&mut self) -> bool {
        let path = if let Some(path) = self.export_path_override.clone() {
            path
        } else {
            let mut dialog = rfd::FileDialog::new()
                .add_filter("HTML document", &["html", "htm"])
                .set_file_name(self.default_export_file_name_for("html"));
            if let Some(parent) = self.document.path.as_ref().and_then(|path| path.parent()) {
                dialog = dialog.set_directory(parent);
            }
            let Some(path) = dialog.save_file() else {
                return false;
            };
            path
        };
        let path = if path.extension().is_none() {
            let mut with_extension = path;
            with_extension.set_extension("html");
            with_extension
        } else {
            path
        };
        self.export_html_to_path(path)
    }

    /// Show the native save dialog (or injected path override) and export RTF.
    pub fn export_rtf_with_dialog(&mut self) -> bool {
        let path = if let Some(path) = self.export_path_override.clone() {
            path
        } else {
            let mut dialog = rfd::FileDialog::new()
                .add_filter("Rich Text Format", &["rtf"])
                .set_file_name(self.default_export_file_name_for("rtf"));
            if let Some(parent) = self.document.path.as_ref().and_then(|path| path.parent()) {
                dialog = dialog.set_directory(parent);
            }
            let Some(path) = dialog.save_file() else {
                return false;
            };
            path
        };
        let path = if path.extension().is_none() {
            let mut with_extension = path;
            with_extension.set_extension("rtf");
            with_extension
        } else {
            path
        };
        self.export_rtf_to_path(path)
    }

    fn default_export_file_name(&self) -> String {
        let display = self.document.display_name();
        let stem = Path::new(&display)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .unwrap_or("worksheet");
        format!("{stem}.pdf")
    }

    fn temp_pdf_path(&self) -> PathBuf {
        let display = self.document.display_name();
        let raw_stem = Path::new(&display)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("worksheet");
        let stem: String = raw_stem
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                    ch
                } else {
                    '_'
                }
            })
            .take(48)
            .collect();
        let stem = if stem.is_empty() {
            "worksheet".to_string()
        } else {
            stem
        };
        let count = TEMP_PDF_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "mathcrab-{stem}-{}-{count}.pdf",
            std::process::id()
        ))
    }

    /// Show the native save dialog (or the injected path override) and export
    /// the selected pages to PDF.
    ///
    /// Returns `true` when a PDF was written. Cancelling the dialog returns
    /// `false` without touching status; write or serialization errors are
    /// reported through [`Self::status_error`].
    pub fn export_pdf_with_dialog(&mut self, selection: PageSelection) -> bool {
        let path = if let Some(path) = self.export_path_override.clone() {
            path
        } else {
            let mut dialog = rfd::FileDialog::new()
                .add_filter("PDF document", &["pdf"])
                .set_file_name(self.default_export_file_name());
            if let Some(parent) = self.document.path.as_ref().and_then(|path| path.parent()) {
                dialog = dialog.set_directory(parent);
            }
            let Some(path) = dialog.save_file() else {
                return false;
            };
            path
        };
        let path = if path.extension().is_none() {
            let mut with_extension = path;
            with_extension.set_extension("pdf");
            with_extension
        } else {
            path
        };
        self.export_pdf_to_path(path, selection)
    }

    /// Export the current page through the interactive save dialog/override.
    pub fn export_current_page_with_dialog(&mut self) -> bool {
        let page = self.current_page.min(self.page_count().saturating_sub(1));
        self.export_pdf_with_dialog(PageSelection::SinglePage(page))
    }

    /// Export a temporary PDF and print it or open it in the system viewer.
    ///
    /// Printing is attempted through [`crate::platform::print_file`]; when no
    /// print hook is available (or spawning it fails) the exported temporary
    /// PDF is opened with [`crate::platform::open_file`] and its path is shown
    /// in the status notice. Failures are surfaced in the status bar; the
    /// temporary file is left in place for manual opening.
    pub fn print_or_open_pdf(&mut self, selection: PageSelection) -> bool {
        let path = self.temp_pdf_path();
        self.sync_sheet_if_needed();
        let context = self.pdf_export_context();
        let setup = self.effective_export_page_setup();
        match export_pdf_with_presentation_to_path(
            &path,
            &self.document.worksheet.title,
            &self.document.worksheet.pages,
            &self.sheet.regions,
            &self.sheet.document_regions,
            &self.document.worksheet.header_footer,
            &context,
            selection,
            setup.as_ref(),
        ) {
            Ok(report) => {
                self.status_error = None;
                match crate::platform::print_file(&path) {
                    Ok(()) => {
                        self.status_notice = Some(format!(
                            "Sent {} page(s) to the system print queue: {}",
                            report.page_count,
                            path.display()
                        ));
                        true
                    }
                    Err(print_error) => match crate::platform::open_file(&path) {
                        Ok(()) => {
                            self.status_notice = Some(format!(
                                "Printing unavailable ({print_error}); opened exported PDF: {}",
                                path.display()
                            ));
                            true
                        }
                        Err(open_error) => {
                            self.status_notice = None;
                            self.status_error = Some(format!(
                                "Printing failed ({print_error}) and opening the exported PDF failed ({open_error}): {}",
                                path.display()
                            ));
                            false
                        }
                    },
                }
            }
            Err(error) => {
                self.status_notice = None;
                self.status_error = Some(format!("Failed to export PDF: {error}"));
                false
            }
        }
    }

    /// Write an autosave recovery snapshot now when the document is dirty.
    ///
    /// Returns the snapshot `.mcrab` path when written; autosave failures are
    /// surfaced through the status bar and never panic.
    pub fn autosave_now(&mut self) -> Option<PathBuf> {
        self.flush_editor_journal();
        let dir = self.autosave_dir.clone()?;
        if !self.document.dirty && !self.editor.dirty() {
            return None;
        }
        let mut materialized =
            materialize_worksheet_for_save(&self.document.worksheet, &self.editor);
        let _ = crate::domain::materialize_solve_block_sources(&mut materialized, &self.editor);
        match write_recovery_snapshot(&dir, &materialized, self.document.path.as_deref()) {
            Ok(snapshot) => Some(snapshot.snapshot_path),
            Err(error) => {
                self.status_error = Some(format!("Autosave failed: {error}"));
                None
            }
        }
    }

    /// Restore the newest pending recovery snapshot as a dirty document and
    /// delete its snapshot files.
    pub fn restore_recovery(&mut self) -> bool {
        let Some(snapshot) = self.recovery_pending.first().cloned() else {
            return false;
        };
        match load_document(&snapshot.snapshot_path) {
            Ok(mut document) => {
                document.path = snapshot.original_path.clone();
                document.dirty = true;
                let _ = remove_recovery_snapshot(&snapshot);
                self.recovery_pending
                    .retain(|item| item.snapshot_path != snapshot.snapshot_path);
                self.apply_loaded_document(document);
                self.document.dirty = true;
                self.status_error = None;
                self.sync_sheet_if_needed();
                true
            }
            Err(error) => {
                self.status_error = Some(format!("Failed to restore snapshot: {error}"));
                false
            }
        }
    }

    /// Discard the newest pending recovery snapshot and delete its files.
    pub fn discard_recovery(&mut self) -> bool {
        let Some(snapshot) = self.recovery_pending.first().cloned() else {
            return false;
        };
        if let Err(error) = remove_recovery_snapshot(&snapshot) {
            self.status_error = Some(format!("Failed to discard snapshot: {error}"));
            return false;
        }
        self.recovery_pending
            .retain(|item| item.snapshot_path != snapshot.snapshot_path);
        true
    }

    fn persist_preferences(&self) {
        if let Some(path) = &self.prefs_path {
            let _ = save_preferences(path, &self.preferences);
        }
    }

    fn sync_zoom_preference(&mut self) {
        let zoom = self.model.view.zoom();
        if (self.preferences.zoom - zoom).abs() > f32::EPSILON {
            self.preferences.zoom = zoom;
            self.persist_preferences();
        }
    }

    fn flush_editor_journal(&mut self) {
        let transactions = self.editor.drain_journal();
        for transaction in transactions {
            self.history.record_text(transaction);
            self.document.mark_dirty();
        }
    }

    fn capture_snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot {
            worksheet: self.document.worksheet.clone(),
            editor: self.editor.snapshot_content(),
            selected_region: self.model.selected_region,
            current_page: self.current_page,
            view: self.model.view,
        }
    }

    fn selected_ids(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self.model.selected_regions.iter().copied().collect();
        if let Some(primary) = self.model.selected_region
            && !ids.contains(&primary)
        {
            ids.push(primary);
        }
        ids
    }

    fn is_region_selected(&self, id: u64) -> bool {
        self.model.selected_region == Some(id) || self.model.selected_regions.contains(&id)
    }

    fn finish_structural(&mut self, label: &str, before: DocumentSnapshot) -> bool {
        let after = self.capture_snapshot();
        if before.worksheet == after.worksheet && before.editor == after.editor {
            return false;
        }
        self.history.record_structural(StructuralTransaction {
            label: label.to_string(),
            before,
            after,
        });
        self.document.mark_dirty();
        self.history.break_coalescing();
        self.structure_revision = self.structure_revision.wrapping_add(1);
        self.sync_sheet_if_needed();
        true
    }

    fn restore_snapshot(&mut self, snapshot: &DocumentSnapshot) {
        self.document.worksheet = snapshot.worksheet.clone();
        self.editor.restore_content(snapshot.editor.clone());
        self.model.set_selection(snapshot.selected_region);
        self.current_page = snapshot
            .current_page
            .min(self.document.worksheet.pages.len().saturating_sub(1));
        self.model.view = snapshot.view;
        self.active_geometry = None;
        self.active_text_geometry = None;
        self.active_rich_geometry = None;
        self.drag_selection_anchor = None;
        self.rich_drag_anchor = None;
        self.region_drag = None;
        self.resize_drag = None;
        self.plot3d_drag = None;
        self.marquee = None;
        self.placement = None;
        self.insertion = None;
        self.struct_editor = None;
        self.struct_select_all = false;
        self.active_slot_map = None;
        self.plot_field_edit = None;
        self.plot_hover = None;
        if let Some(active_id) = self.editor.active_region()
            && self.editor.region_is_math(active_id)
        {
            self.init_struct_editor_for(active_id);
        }
        self.pending_region_focus = None;
        self.last_focused_region = None;
        self.structure_revision = self.structure_revision.wrapping_add(1);
    }

    fn effective_format_options(&self) -> FormatOptions {
        let mut opts = self.ribbon_state.to_format_options();
        opts.show_units = self.document.worksheet.settings.show_units;
        opts
    }

    /// Collect all variable and function names defined in reading order up to
    /// and including `target_region_id`.
    ///
    /// Used so worksheet-defined identifiers (such as `g := 9.81 m/s²` or
    /// `F := mass · g`) shadow physical unit symbols (`g` gram, `F` Farad)
    /// when styling math expressions.
    fn defined_names_up_to(&self, target_region_id: u64) -> HashSet<String> {
        let mut defined = HashSet::new();
        for region in self.document.worksheet.evaluation_order() {
            let is_target = region.id == target_region_id;
            if let mathcrab_document::RegionKind::Control(control) = &region.kind {
                defined.insert(control.variable.clone());
            }
            if let mathcrab_document::RegionKind::Table(table) = &region.kind {
                for column in &table.columns {
                    defined.insert(column.name.clone());
                }
            }
            if let mathcrab_document::RegionKind::Math(ws_stmt) = &region.kind {
                // If actively editing this region in StructEditor, inspect its live LHS.
                if let Some((active_id, se)) = &self.struct_editor
                    && *active_id == region.id
                    && self.editor.active_region() == Some(region.id)
                {
                    if let MathEditStmt::Define { lhs, .. }
                    | MathEditStmt::GlobalDefine { lhs, .. } = se.stmt()
                    {
                        match lhs {
                            MathEditNode::Token(name) => {
                                let trimmed = name.trim();
                                if !trimmed.is_empty() {
                                    defined.insert(trimmed.to_string());
                                }
                            }
                            MathEditNode::Call { name, .. } => {
                                let trimmed = name.trim();
                                if !trimmed.is_empty() {
                                    defined.insert(trimmed.to_string());
                                }
                            }
                            _ => {}
                        }
                    }
                    if is_target {
                        let mut locals = HashSet::new();
                        collect_edit_stmt_local_names(se.stmt(), &mut locals);
                        defined.extend(locals);
                    }
                } else {
                    let stmt = match self.editor.region_parse_state(region.id) {
                        Some(ParseState::Valid(parsed)) => Some(parsed),
                        Some(ParseState::Empty) => None,
                        Some(ParseState::Invalid(_)) => {
                            let source = self.editor.region_source(region.id).unwrap_or_default();
                            if let Some(se) = StructEditor::from_incomplete_source(source) {
                                if is_target {
                                    collect_edit_stmt_local_names(se.stmt(), &mut defined);
                                }
                                if let MathEditStmt::Define { lhs, .. }
                                | MathEditStmt::GlobalDefine { lhs, .. } = se.stmt()
                                    && let MathEditNode::Token(name)
                                    | MathEditNode::Call { name, .. } = lhs
                                {
                                    defined.insert(name.trim().to_string());
                                }
                                None
                            } else {
                                self.editor.region_last_valid_statement(region.id)
                            }
                        }
                        None => Some(ws_stmt),
                    };
                    if let Some(stmt) = stmt {
                        match stmt {
                            Statement::Define { name, .. }
                            | Statement::GlobalDefine { name, .. }
                            | Statement::DefineFunction { name, .. } => {
                                defined.insert(name.clone());
                            }
                            Statement::Evaluate(_) | Statement::SymbolicEval { .. } => {}
                        }
                        if is_target {
                            let mut locals = HashSet::new();
                            collect_statement_local_names(stmt, &mut locals);
                            defined.extend(locals);
                        }
                    }
                }
            }
            if is_target {
                break;
            }
        }
        defined
    }

    fn rebuild_sheet(&mut self, evaluate: bool) {
        let opts = self.effective_format_options();
        let margins = self.effective_margins();
        let base_dir = controls::worksheet_base_dir(self.document.path.as_deref());
        self.evaluator
            .set_io_policy(Some(controls::worksheet_io_policy(
                self.document.path.as_deref(),
            )));
        self.sheet = WorksheetView::from_worksheet_with_engine_config_and_base(
            &self.document.worksheet,
            &self.editor,
            &mut self.evaluator,
            &opts,
            &self.display_units,
            margins,
            evaluate,
            Some(&base_dir),
        );
        if self.editor.dirty() {
            self.document.mark_dirty();
        }
        self.rebuild_active_geometry();
    }

    fn sync_sheet_if_needed(&mut self) {
        self.flush_editor_journal();
        let revision = self.editor.revision();
        let active = self.editor.active_region();
        let settings_changed = !crate::calculation::same_evaluation_settings(
            self.evaluator.calculation_settings(),
            &self.document.worksheet.calculation,
        );
        if revision == self.last_sheet_revision
            && active == self.last_sheet_active
            && self.structure_revision == self.last_structure_revision
            && !settings_changed
        {
            return;
        }
        self.last_sheet_revision = revision;
        self.last_sheet_active = active;
        self.last_structure_revision = self.structure_revision;
        let auto = self.document.worksheet.calculation.auto_recalculate;
        self.rebuild_sheet(auto);
    }

    fn rebuild_active_geometry(&mut self) {
        self.active_geometry = None;
        self.active_text_geometry = None;
        self.active_rich_geometry = None;
        let Some(region_id) = self.editor.active_region() else {
            return;
        };
        let Some(region) = self
            .sheet
            .regions
            .iter()
            .find(|region| region.id == region_id)
        else {
            return;
        };
        let page_origin = self.sheet.page_origin(region.page);
        let content_origin = Point {
            x: page_origin.x + region.pos.x + REGION_PADDING,
            y: page_origin.y + region.pos.y + REGION_PADDING,
        };
        match &region.kind {
            RegionDisplayKind::Math {
                source,
                layout,
                outcome,
                parse_error,
                editing,
                ..
            } => {
                let style = LayoutStyle::new(MATH_FONT_SIZE);
                let lines =
                    math_lines_for(layout, *editing, parse_error.is_some(), outcome.as_ref());
                let parsed_valid = parse_error.is_none() && !source.trim().is_empty();
                let layout_geometry =
                    parsed_valid.then(|| MathGeometry::from_math_layout(source, layout, &style));
                let linear_geometry = MathGeometry::from_linear_source(source, SOURCE_FONT_SIZE);
                self.active_geometry = Some(ActiveGeometry {
                    region_id,
                    content_origin,
                    lines,
                    layout_geometry,
                    linear_geometry,
                    parsed_valid,
                });
            }
            RegionDisplayKind::Text { text, .. } => {
                let wrap_width = (region.bounds.width - 2.0 * REGION_PADDING).max(1.0);
                let geometry =
                    TextGeometry::new(text, wrap_width, TEXT_FONT_SIZE, TEXT_LINE_HEIGHT);
                self.active_text_geometry = Some(ActiveTextGeometry {
                    region_id,
                    content_origin,
                    geometry,
                });
            }
            RegionDisplayKind::RichText { .. } => {}
            RegionDisplayKind::Plot { .. } => {}
        }
    }

    fn active_math_editing(&self) -> bool {
        self.struct_editor
            .as_ref()
            .is_some_and(|(id, _)| self.editor.active_region() == Some(*id))
    }

    fn init_struct_editor_for(&mut self, region_id: u64) {
        let mut se = match self.editor.region_parse_state(region_id) {
            Some(ParseState::Valid(stmt)) => {
                if matches!(stmt, Statement::Evaluate(_))
                    && self.editor.region_has_explicit_eval(region_id) == Some(false)
                {
                    let source = self.editor.region_source(region_id).unwrap_or_default();
                    StructEditor::from_source(source)
                        .unwrap_or_else(|_| StructEditor::from_statement(stmt))
                } else {
                    StructEditor::from_statement(stmt)
                }
            }
            Some(ParseState::Empty) => StructEditor::new_empty(),
            Some(ParseState::Invalid(_)) => {
                let source = self
                    .editor
                    .region_source(region_id)
                    .unwrap_or_default()
                    .to_string();
                // Incomplete structured expressions round-trip through their
                // canonical source with placeholder slots intact. Never fall
                // back to a stale last-valid AST and discard the user's tree.
                StructEditor::from_source(&source).unwrap_or_else(|_| StructEditor::new_empty())
            }
            None => self
                .document
                .worksheet
                .region(region_id)
                .and_then(|r| match &r.kind {
                    mathcrab_document::RegionKind::Math(stmt) => {
                        Some(StructEditor::from_statement(stmt))
                    }
                    mathcrab_document::RegionKind::Text(_) => None,
                    _ => None,
                })
                .unwrap_or_else(StructEditor::new_empty),
        };
        if matches!(se.stmt(), MathEditStmt::Evaluate { .. })
            && let Some(unit) = self.display_units.get(&region_id)
        {
            se.set_unit_slot(Some(unit));
        }
        self.struct_editor = Some((region_id, se));
        self.struct_select_all = false;
        self.active_slot_map = None;
    }

    fn sync_struct_editor_to_session(&mut self) {
        self.sync_struct_editor_to_session_inner(true);
    }

    fn sync_struct_editor_to_session_inner(&mut self, record_history: bool) {
        let Some((region_id, se)) = &self.struct_editor else {
            return;
        };
        let region_id = *region_id;
        if self.editor.active_region() != Some(region_id) {
            return;
        }
        if matches!(se.stmt(), MathEditStmt::Evaluate { .. }) {
            if let Some(unit) = se
                .unit_slot_source()
                .map(|u| u.trim().to_string())
                .filter(|u| !u.is_empty())
            {
                self.display_units.insert(region_id, unit);
            } else {
                self.display_units.remove(&region_id);
            }
        } else {
            self.display_units.remove(&region_id);
        }
        let canonical = if matches!(se.stmt(), MathEditStmt::Bare(MathEditNode::Placeholder)) {
            String::new()
        } else if let Some(stmt) = se.to_statement() {
            if se.unit_slot_source().is_some() {
                linear_source_for_statement(&stmt)
            } else {
                let s = se.to_canonical_source();
                if mathcrab_parser::parse_statement(&s).is_ok() {
                    s
                } else {
                    linear_source_for_statement(&stmt)
                }
            }
        } else {
            se.to_canonical_source()
        };
        if record_history {
            self.editor.set_active_source(&canonical);
        } else {
            self.editor.set_active_source_without_history(&canonical);
        }
        if self.editor.dirty() {
            self.document.mark_dirty();
        }
        self.active_slot_map = None;
        self.structure_revision = self.structure_revision.wrapping_add(1);
    }

    fn apply_math_action(&mut self, action: MathEditAction) -> MathEditOutcome {
        let is_history_action = matches!(action, MathEditAction::Undo | MathEditAction::Redo);
        if self.struct_select_all {
            match action {
                MathEditAction::Backspace | MathEditAction::Delete => {
                    self.struct_select_all = false;
                    if let Some((_, se)) = &mut self.struct_editor {
                        *se = StructEditor::new_empty();
                    }
                    self.sync_struct_editor_to_session();
                    return MathEditOutcome::Changed;
                }
                MathEditAction::InsertChar(ch)
                    if !matches!(ch, ' ' | '/' | '^' | '\\' | '(' | '|' | '[') =>
                {
                    self.struct_select_all = false;
                    if let Some((_, se)) = &mut self.struct_editor {
                        *se = StructEditor::new_empty();
                    }
                }
                _ => {
                    self.struct_select_all = false;
                }
            }
        }
        let outcome = {
            let Some((region_id, se)) = &mut self.struct_editor else {
                return MathEditOutcome::NoOp;
            };
            if self.editor.active_region() != Some(*region_id) {
                return MathEditOutcome::NoOp;
            }
            se.apply(action)
        };
        match outcome {
            MathEditOutcome::CommitAndAdvance => {
                let active_region = self.editor.active_region();
                let pruned = active_region.is_some_and(|region_id| {
                    self.prune_empty_region_on_exit == Some(region_id)
                        && self
                            .editor
                            .region_source(region_id)
                            .is_none_or(|source| source.trim().is_empty())
                });
                let next_insertion =
                    active_region.and_then(|region_id| self.insertion_below(region_id));
                self.finish_editing();
                if !pruned {
                    self.model.clear_selection();
                }
                self.surrender_region_focus = active_region;
                // The committed region is shorter than it was while editing.
                self.sync_sheet_if_needed();
                self.insertion = active_region
                    .and_then(|region_id| self.insertion_below(region_id))
                    .or(next_insertion);
            }
            MathEditOutcome::Changed | MathEditOutcome::RequestEval => {
                self.sync_struct_editor_to_session_inner(!is_history_action);
            }
            MathEditOutcome::NoOp => {}
        }
        outcome
    }

    /// Insertion point on the first grid row below a region, kept inside the
    /// container (area or solve block band) the region belongs to.
    fn insertion_below(&self, region_id: u64) -> Option<InsertionPoint> {
        let region = self.sheet.regions.iter().find(|r| r.id == region_id)?;
        let spacing =
            page_presentation::grid_spacing_pt(self.document.worksheet.page_presentation.grid_size);
        let bottom = region.pos.y + region.bounds.height;
        // Half a point of slack keeps a region that ends on a grid line from
        // skipping a row through rounding noise.
        let row = ((bottom - 0.5) / spacing).ceil() * spacing;
        let below = mathcrab_document::Position {
            x: region.pos.x,
            y: row.max(region.pos.y + spacing),
        };
        let parent_band =
            document_regions::solve_block_role_of(&self.document.worksheet, region_id);
        let parent_area = if parent_band.is_some() {
            None
        } else {
            document_regions::parent_area_of(&self.document.worksheet, region_id)
        };
        // Solve block equations are stacked, not grid-snapped.
        let pos = if parent_band.is_some() {
            mathcrab_document::Position {
                x: region.pos.x,
                y: bottom + document_regions::SOLVE_BLOCK_BAND_GAP_PT,
            }
        } else {
            snap_to_grid(&self.document.worksheet, region.page, below)
        };
        Some(InsertionPoint {
            page: region.page,
            pos,
            parent_area,
            parent_band,
        })
    }

    fn apply_math_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.struct_select_all {
            self.struct_select_all = false;
            if let Some((_, se)) = &mut self.struct_editor {
                *se = StructEditor::new_empty();
            }
        }
        let in_solve_block_constraint = self
            .editor
            .active_region()
            .and_then(|id| document_regions::solve_block_role_of(&self.document.worksheet, id))
            .is_some_and(|(_, role)| role == mathcrab_document::SolveBlockRole::Constraint);
        let chars: Vec<char> = text.chars().collect();
        let multi_char = chars.len() > 1;
        let mut any_changed = false;
        let mut prev_non_space: Option<char> = None;
        for (idx, &ch) in chars.iter().enumerate() {
            let effective_ch = if multi_char && ch == ' ' {
                let in_string = self.struct_editor.as_ref().is_some_and(|(_, se)| {
                    matches!(
                        se.node_at(&se.cursor().path),
                        Some(MathEditNode::StringLit(_))
                    )
                });
                if in_string {
                    Some(' ')
                } else {
                    let next_non_space = chars[idx + 1..].iter().copied().find(|c| *c != ' ');
                    if prev_non_space.is_some_and(|p| p.is_ascii_digit())
                        && next_non_space.is_some_and(|n| n.is_alphabetic() || n == '°')
                    {
                        Some('*')
                    } else {
                        None
                    }
                }
            } else {
                Some(ch)
            };
            if ch != ' ' {
                prev_non_space = Some(ch);
            }
            let Some(ch_to_send) = effective_ch else {
                continue;
            };
            let outcome = {
                let Some((region_id, se)) = &mut self.struct_editor else {
                    return;
                };
                if self.editor.active_region() != Some(*region_id) {
                    return;
                }
                if in_solve_block_constraint && ch_to_send == '=' {
                    // `==`, `<=`, and `>=` all map to a single comparison
                    // operator, so a second `=` completes the open one.
                    if se.cursor_at_compare_rhs_placeholder() {
                        se.apply(MathEditAction::InsertChar('='))
                    } else {
                        se.apply(MathEditAction::InsertBoldEqual)
                    }
                } else {
                    se.apply(MathEditAction::InsertChar(ch_to_send))
                }
            };
            if matches!(
                outcome,
                MathEditOutcome::Changed | MathEditOutcome::RequestEval
            ) {
                any_changed = true;
            }
        }
        if any_changed {
            self.sync_struct_editor_to_session();
        }
    }

    fn copy_math_selection(&self) -> Option<String> {
        let (region_id, se) = self.struct_editor.as_ref()?;
        if self.editor.active_region() != Some(*region_id) {
            return None;
        }
        if !self.struct_select_all && se.cursor().has_selection() {
            let path = se.selected_path();
            if let Some(node) = se.node_at(&path) {
                return Some(node.to_canonical_source());
            }
        }
        Some(se.to_canonical_source())
    }

    fn cut_math_selection(&mut self) -> Option<String> {
        let copied = self.copy_math_selection()?;
        let is_full_root = self.struct_select_all
            || self.struct_editor.as_ref().is_some_and(|(_, se)| {
                se.cursor().has_selection() && se.selected_path().len() <= 1
            });
        self.struct_select_all = false;
        if is_full_root {
            if let Some((_, se)) = &mut self.struct_editor {
                *se = StructEditor::new_empty();
            }
            self.sync_struct_editor_to_session();
        } else {
            self.apply_math_action(MathEditAction::Backspace);
        }
        Some(copied)
    }

    fn paste_math_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let replace_all = self.struct_select_all
            || self.struct_editor.as_ref().is_some_and(|(_, se)| {
                matches!(se.stmt(), MathEditStmt::Bare(MathEditNode::Placeholder))
                    || (se.cursor().has_selection() && se.selected_path().len() <= 1)
            });
        self.struct_select_all = false;
        if replace_all && let Ok(parsed) = StructEditor::from_source(text) {
            if let Some((_, se)) = &mut self.struct_editor {
                *se = parsed;
            }
            self.sync_struct_editor_to_session();
            return;
        }
        self.apply_math_text(text);
    }

    /// Force a full worksheet recalculation (`F5` / `Ctrl+F5` / Calculate Now).
    pub fn force_recalculate(&mut self) {
        self.finish_editing();
        self.flush_editor_journal();
        self.last_sheet_revision = self.editor.revision();
        self.last_sheet_active = self.editor.active_region();
        self.structure_revision = self.structure_revision.wrapping_add(1);
        self.last_structure_revision = self.structure_revision;
        self.rebuild_sheet(true);
        self.status_notice = Some("Worksheet recalculated".to_string());
    }

    /// Alias for Calculate Now (F5).
    pub fn calculate_now(&mut self) {
        self.force_recalculate();
    }

    fn current_insert_position(&self) -> (usize, mathcrab_document::Position) {
        if let Some(point) = self.insertion_point() {
            return (point.page, point.pos);
        }
        let page = self
            .current_page
            .min(self.document.worksheet.pages.len().saturating_sub(1));
        let margins = self.effective_margins();
        let count = self.document.worksheet.regions().len() as f32;
        (
            page,
            mathcrab_document::Position {
                x: margins.left.max(24.0),
                y: (margins.top.max(24.0) + (count % 14.0) * 22.0).min(680.0),
            },
        )
    }

    fn mutate_document<F>(&mut self, label: &str, mutate: F) -> bool
    where
        F: FnOnce(&mut mathcrab_document::Worksheet) -> bool,
    {
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        if !mutate(&mut self.document.worksheet) {
            return false;
        }
        self.finish_structural(label, before)
    }

    /// Switch between Page View and Draft View (persisted in the document).
    pub fn set_page_view_mode(&mut self, mode: PageViewMode) -> bool {
        if self.document.worksheet.page_presentation.view_mode == mode {
            return false;
        }
        self.mutate_document("set page view mode", |worksheet| {
            worksheet.page_presentation.view_mode = mode;
            true
        })
    }

    /// Current page view mode.
    pub fn page_view_mode(&self) -> PageViewMode {
        self.document.worksheet.page_presentation.view_mode
    }

    /// Select the Standard or Fine grid spacing.
    pub fn set_grid_size(&mut self, size: GridSize) -> bool {
        if self.document.worksheet.page_presentation.grid_size == size {
            return false;
        }
        self.mutate_document("set grid size", |worksheet| {
            worksheet.page_presentation.grid_size = size;
            true
        })
    }

    /// Select the worksheet grid size.
    pub fn grid_size(&self) -> GridSize {
        self.document.worksheet.page_presentation.grid_size
    }

    /// Toggle the page frame overlay flag.
    pub fn toggle_page_frame(&mut self) -> bool {
        self.mutate_document("toggle page frame", |worksheet| {
            worksheet.page_presentation.show_page_frame =
                !worksheet.page_presentation.show_page_frame;
            true
        })
    }

    /// Set the page frame overlay flag explicitly.
    pub fn set_page_frame(&mut self, show: bool) -> bool {
        if self.document.worksheet.page_presentation.show_page_frame == show {
            return false;
        }
        self.mutate_document("set page frame", |worksheet| {
            worksheet.page_presentation.show_page_frame = show;
            true
        })
    }

    /// Enter Header/Footer editing mode for a band.
    pub fn begin_header_footer_edit(&mut self, band: HeaderFooterBand) -> bool {
        self.begin_header_footer_edit_on_page(band, false)
    }

    fn begin_header_footer_edit_on_page(
        &mut self,
        band: HeaderFooterBand,
        first_page: bool,
    ) -> bool {
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let editor =
            HeaderFooterEditor::begin(&self.document.worksheet.header_footer, band, first_page);
        self.header_footer_editor = Some(editor);
        self.header_footer_before = Some(before);
        true
    }

    /// Insert a dynamic field token into the active header/footer draft.
    pub fn insert_header_footer_field(&mut self, field: HeaderFooterField) -> bool {
        let Some(editor) = &mut self.header_footer_editor else {
            return false;
        };
        editor.insert_field(field);
        true
    }

    /// Append plain text to the active header/footer draft.
    pub fn insert_header_footer_text(&mut self, text: impl Into<String>) -> bool {
        let Some(editor) = &mut self.header_footer_editor else {
            return false;
        };
        editor.insert_text(text);
        true
    }

    /// Commit the active header/footer draft as one structural undo step.
    pub fn commit_header_footer_edit(&mut self) -> bool {
        let Some(editor) = self.header_footer_editor.take() else {
            return false;
        };
        let Some(before) = self.header_footer_before.take() else {
            return false;
        };
        let mut next = self.document.worksheet.header_footer.clone();
        editor.apply_to_set(&mut next);
        if next == self.document.worksheet.header_footer {
            return false;
        }
        self.document.worksheet.header_footer = next;
        self.finish_structural("edit header/footer", before)
    }

    /// Cancel header/footer editing without applying changes.
    pub fn cancel_header_footer_edit(&mut self) -> bool {
        let had_editor = self.header_footer_editor.take().is_some();
        self.header_footer_before = None;
        had_editor
    }

    /// Replace one header/footer band's items as a structural undo step.
    pub fn set_header_footer_items(
        &mut self,
        band: HeaderFooterBand,
        items: Vec<HeaderFooterItem>,
    ) -> bool {
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let target = match band {
            HeaderFooterBand::Header => &mut self.document.worksheet.header_footer.header,
            HeaderFooterBand::Footer => &mut self.document.worksheet.header_footer.footer,
        };
        if *target == items {
            return false;
        }
        *target = items;
        self.finish_structural("edit header/footer", before)
    }

    /// Insert a full-width collapsible area on the active page.
    ///
    /// When top-level regions are selected on one page, the new area wraps
    /// them as editable children. Otherwise the area is placed below existing
    /// content so it never overlaps worksheet regions.
    pub fn insert_collapsible_area(&mut self) -> Option<u64> {
        self.finish_editing();
        self.flush_editor_journal();
        let margins = self.effective_margins();
        let selected: Vec<u64> = self
            .selected_ids()
            .into_iter()
            .filter(|id| {
                self.document.worksheet.region(*id).is_some_and(|region| {
                    !matches!(
                        region.kind,
                        RegionKind::Area(_) | RegionKind::SolveBlock(_) | RegionKind::PageBreak
                    )
                })
            })
            .collect();
        let selection_page = selected
            .first()
            .and_then(|id| self.document.worksheet.region_page(*id).or(Some(0)));
        let all_same_page = selection_page.is_some()
            && selected
                .iter()
                .all(|id| self.document.worksheet.region_page(*id).or(Some(0)) == selection_page);
        let before = self.capture_snapshot();
        let id = if !selected.is_empty() && all_same_page {
            let page = selection_page.unwrap_or(self.current_page);
            let mut min_y = f32::INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            let mut selected_positions = Vec::with_capacity(selected.len());
            for region_id in &selected {
                let Some(stored) = self.document.worksheet.region(*region_id) else {
                    continue;
                };
                let rect =
                    if let Some(region) = self.sheet.regions.iter().find(|r| r.id == *region_id) {
                        self.sheet.region_rect(region)
                    } else if let Some(region) = self.sheet.document_region(*region_id) {
                        self.sheet.document_region_rect(region)
                    } else {
                        continue;
                    };
                let stored_x = stored.pos.x;
                let stored_y = stored.pos.y;
                selected_positions.push((*region_id, stored_x, stored_y));
                min_y = min_y.min(stored_y);
                max_y = max_y.max(stored_y + rect.height);
            }
            if !min_y.is_finite() || !max_y.is_finite() {
                min_y = margins.top.max(72.0);
                max_y = min_y + 24.0;
            }
            let top = (min_y - AREA_HEADER_HEIGHT_PT - 6.0).max(margins.top.max(0.0));
            let height = (max_y - top + document_regions::AREA_CONTENT_PADDING_PT)
                .max(document_regions::AREA_DEFAULT_HEIGHT_PT);
            let area_id = document_regions::insert_collapsible_area(
                &mut self.document.worksheet,
                page,
                mathcrab_document::Position {
                    x: margins.left,
                    y: top,
                },
            )?;
            if let Some(region) = self.document.worksheet.region_mut(area_id)
                && let RegionKind::Area(area) = &mut region.kind
            {
                area.height = height;
            }
            for (region_id, stored_x, stored_y) in selected_positions {
                let local_pos = mathcrab_document::Position {
                    x: (stored_x - margins.left).max(document_regions::AREA_CHILD_INDENT_PT),
                    y: (stored_y - top).max(AREA_HEADER_HEIGHT_PT + 2.0),
                };
                document_regions::adopt_region_into_area(
                    &mut self.document.worksheet,
                    area_id,
                    region_id,
                    local_pos,
                );
            }
            if let Some(region) = self.document.worksheet.region_mut(area_id)
                && let RegionKind::Area(area) = &mut region.kind
            {
                area.height = area.height.max(height);
            }
            area_id
        } else {
            let page = self
                .current_page
                .min(self.document.worksheet.pages.len().saturating_sub(1));
            let existing_point = self.insertion_point().filter(|point| point.page == page);
            let free_y = self.free_band_insert_y(page, document_regions::AREA_DEFAULT_HEIGHT_PT);
            let y = existing_point
                .filter(|point| point.pos.y >= free_y - 2.0)
                .map_or(free_y, |point| point.pos.y);
            document_regions::insert_collapsible_area(
                &mut self.document.worksheet,
                page,
                mathcrab_document::Position { x: margins.left, y },
            )?
        };
        self.model.set_selection(Some(id));
        self.current_page = self
            .document
            .worksheet
            .region_page(id)
            .unwrap_or(self.current_page);
        self.insertion = None;
        self.finish_structural("insert collapsible area", before);
        Some(id)
    }

    fn free_band_insert_y(&self, page: usize, band_height: f32) -> f32 {
        let margins = self.effective_margins();
        let page_height = self
            .document
            .worksheet
            .pages
            .get(page)
            .map_or(792.0, |info| info.height);
        let mut bottom = margins.top.max(24.0);
        for region in self.document.worksheet.regions() {
            if self.document.worksheet.region_page(region.id).unwrap_or(0) != page {
                continue;
            }
            let Some(placement) = self.sheet.layout.placement(region.id) else {
                continue;
            };
            if placement.hidden || placement.parent.is_some() {
                continue;
            }
            let height = match &region.kind {
                RegionKind::Area(_) => self
                    .sheet
                    .layout
                    .area(region.id)
                    .map_or(placement.bounds.height, |area| area.expanded_height),
                _ => placement.bounds.height,
            };
            // Stored coordinates describe the expanded layout; collapsing an
            // area shifts following regions up only at display time.
            bottom = bottom.max(region.pos.y + height);
        }
        let base = if bottom <= margins.top.max(24.0) {
            margins.top.max(72.0)
        } else {
            bottom + 12.0
        };
        base.min((page_height - band_height).max(margins.top))
    }

    /// Selected top-level collapsible area id, if the selection is an area.
    pub fn selected_area_id(&self) -> Option<u64> {
        let selected = self.model.selected_region?;
        let top = document_regions::top_level_region_id(&self.document.worksheet, selected)?;
        let region = self.document.worksheet.region(top)?;
        if matches!(region.kind, RegionKind::Area(_)) {
            Some(top)
        } else {
            None
        }
    }

    /// Toggle collapse/expand of one collapsible area.
    pub fn toggle_area_collapsed(&mut self, area_id: u64) -> Option<bool> {
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let next = document_regions::toggle_area_collapsed(&mut self.document.worksheet, area_id)?;
        self.finish_structural("toggle area collapse", before);
        Some(next)
    }

    /// Toggle border visibility of one collapsible area.
    pub fn toggle_area_border(&mut self, area_id: u64) -> Option<bool> {
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let next = document_regions::toggle_area_border(&mut self.document.worksheet, area_id)?;
        self.finish_structural("toggle area border", before);
        Some(next)
    }

    /// Toggle lock flag of one collapsible area.
    pub fn toggle_area_locked(&mut self, area_id: u64) -> Option<bool> {
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let next = document_regions::toggle_area_locked(&mut self.document.worksheet, area_id)?;
        self.finish_structural("toggle area lock", before);
        Some(next)
    }

    /// Insert a page-break marker on the active page.
    pub fn insert_page_break(&mut self) -> Option<u64> {
        self.finish_editing();
        self.flush_editor_journal();
        let (page, pos) = self.current_insert_position();
        let before = self.capture_snapshot();
        let id = document_regions::insert_page_break(&mut self.document.worksheet, page, pos)?;
        self.model.set_selection(Some(id));
        self.current_page = page;
        self.insertion = None;
        self.finish_structural("insert page break", before);
        Some(id)
    }

    /// Insert an input table on the active page.
    pub fn insert_input_table(&mut self) -> Option<u64> {
        self.finish_editing();
        self.flush_editor_journal();
        let (page, pos) = self.current_insert_position();
        let before = self.capture_snapshot();
        let id = document_regions::insert_input_table(&mut self.document.worksheet, page, pos)?;
        self.model.set_selection(Some(id));
        self.current_page = page;
        self.insertion = None;
        self.finish_structural("insert input table", before);
        Some(id)
    }

    /// Insert a clean, empty Solve Block container on the active page.
    pub fn insert_solve_block(&mut self) -> Option<u64> {
        self.finish_editing();
        self.flush_editor_journal();
        let margins = self.effective_margins();
        let page = self
            .current_page
            .min(self.document.worksheet.pages.len().saturating_sub(1));
        let free_y = self.free_band_insert_y(page, 150.0);
        let existing_point = self.insertion_point().filter(|point| point.page == page);
        let y = existing_point
            .filter(|point| point.pos.y >= free_y - 2.0)
            .map_or(free_y, |point| point.pos.y);
        let pos = mathcrab_document::Position { x: margins.left, y };
        let before = self.capture_snapshot();
        let id = document_regions::insert_solve_block(&mut self.document.worksheet, page, pos)?;
        self.model.set_selection(Some(id));
        self.current_page = page;
        self.finish_structural("insert solve block", before);
        // Prime opens a new block with the crosshair in Guess Values.
        self.model.clear_selection();
        self.insertion = self
            .sheet
            .layout
            .solve_block_band_origin(id, mathcrab_document::SolveBlockRole::Guess)
            .map(|(page, pos)| InsertionPoint {
                page,
                pos,
                parent_area: None,
                parent_band: Some((id, mathcrab_document::SolveBlockRole::Guess)),
            });
        Some(id)
    }

    /// Area body under a stacked-document point: returns `(page, area_id,
    /// area_visual_pos, page_local_point)` when the point lies below an
    /// expanded area's header band.
    fn area_body_under_doc_point(
        &self,
        doc_point: Point,
    ) -> Option<(
        usize,
        u64,
        mathcrab_document::Position,
        mathcrab_document::Position,
    )> {
        let page = page_at_doc_point(&self.document.worksheet, doc_point)?;
        let origin = self.sheet.page_origin(page);
        let local = mathcrab_document::Position {
            x: doc_point.x - origin.x,
            y: doc_point.y - origin.y,
        };
        let area_id = self.sheet.layout.area_body_at(page, local)?;
        let visual = self.sheet.layout.area(area_id)?;
        Some((page, area_id, visual.pos, local))
    }

    fn create_area_child_region(
        &mut self,
        area_id: u64,
        page: usize,
        local_page_pos: mathcrab_document::Position,
        tool: RegionTool,
    ) -> Option<u64> {
        let (visual_page, visual_pos) = {
            let visual = self.sheet.layout.area(area_id)?;
            (visual.page, visual.pos)
        };
        if visual_page != page {
            return None;
        }
        if self
            .document
            .worksheet
            .region(area_id)
            .is_some_and(|region| matches!(&region.kind, RegionKind::Area(area) if area.locked))
        {
            self.status_notice = Some("Area is locked".to_string());
            return None;
        }
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let local_pos = mathcrab_document::Position {
            x: (local_page_pos.x - visual_pos.x).max(document_regions::AREA_CHILD_INDENT_PT),
            y: (local_page_pos.y - visual_pos.y).max(AREA_HEADER_HEIGHT_PT + 2.0),
        };
        let kind = match tool {
            RegionTool::Math => RegionKind::Math(Statement::Evaluate(Expr::Number(0.0))),
            RegionTool::Text => RegionKind::Text(String::new()),
            RegionTool::RichText => RegionKind::RichText(RichTextDocument::from_plain_text("")),
        };
        let id = document_regions::append_area_child(
            &mut self.document.worksheet,
            area_id,
            local_pos,
            kind,
        )?;
        match tool {
            RegionTool::Math => {
                self.editor.register_empty_math_region(id);
                self.editor.open_region(&self.document.worksheet, id);
                self.struct_editor = Some((id, StructEditor::new_empty()));
                self.active_slot_map = None;
                self.prune_empty_region_on_exit = Some(id);
            }
            RegionTool::Text => {
                self.editor.register_text_region(id, "");
                self.editor.open_text_region(&self.document.worksheet, id);
                self.struct_editor = None;
                self.active_slot_map = None;
                self.prune_empty_region_on_exit = None;
            }
            RegionTool::RichText => {
                let document = RichTextDocument::from_plain_text("");
                self.editor.register_rich_text_region(id, &document);
                self.editor
                    .open_rich_text_region(&self.document.worksheet, id);
                self.struct_editor = None;
                self.active_slot_map = None;
                self.prune_empty_region_on_exit = None;
            }
        }
        self.model.set_selection(Some(id));
        self.current_page = page;
        self.placement = None;
        self.insertion = None;
        self.finish_structural("create area child region", before);
        Some(id)
    }

    fn begin_solve_block_band_edit(
        &mut self,
        block_id: u64,
        role: mathcrab_document::SolveBlockRole,
    ) -> Option<u64> {
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let id = document_regions::append_solve_block_child(
            &mut self.document.worksheet,
            block_id,
            role,
            RegionKind::Math(Statement::Evaluate(Expr::Number(0.0))),
        )?;
        self.editor.register_empty_math_region(id);
        self.editor.open_region(&self.document.worksheet, id);
        self.struct_editor = Some((id, StructEditor::new_empty()));
        self.active_slot_map = None;
        self.prune_empty_region_on_exit = Some(id);
        self.model.set_selection(Some(id));
        let top = document_regions::top_level_region_id(&self.document.worksheet, block_id)
            .unwrap_or(block_id);
        self.current_page = self
            .document
            .worksheet
            .region_page(top)
            .unwrap_or(self.current_page);
        self.insertion = None;
        self.placement = None;
        self.finish_structural("add solve block equation", before);
        Some(id)
    }

    /// Insert an image region from an existing PNG/JPEG file path.
    pub fn insert_image_from_path(&mut self, path: &Path) -> Option<u64> {
        match document_regions::image_content_from_path(path, 240.0) {
            Ok(content) => self.insert_image_content(content),
            Err(error) => {
                self.status_error = Some(format!(
                    "Failed to insert image {}: {error}",
                    path.display()
                ));
                None
            }
        }
    }

    /// Insert an image region with already-built content.
    pub fn insert_image_content(&mut self, content: ImageContent) -> Option<u64> {
        self.finish_editing();
        self.flush_editor_journal();
        let (page, pos) = self.current_insert_position();
        let before = self.capture_snapshot();
        let id = document_regions::insert_image(&mut self.document.worksheet, page, pos, content)?;
        self.model.set_selection(Some(id));
        self.current_page = page;
        self.insertion = None;
        self.finish_structural("insert image", before);
        self.status_error = None;
        self.status_notice = Some("Inserted image region".to_string());
        Some(id)
    }

    fn insert_image_with_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Image", &["png", "jpg", "jpeg"])
            .pick_file()
        {
            self.insert_image_from_path(&path);
        }
    }

    /// Current active Ribbon tab.
    pub fn ribbon_tab(&self) -> RibbonTab {
        self.ribbon_state.active_tab
    }

    /// Switch the active Ribbon tab programmatically.
    pub fn set_ribbon_tab(&mut self, tab: RibbonTab) {
        self.ribbon_state.select_tab(tab);
    }

    /// Current Functions browser state.
    pub fn functions_browser(&self) -> &FunctionBrowser {
        &self.functions_browser
    }

    /// Mutable Functions browser state (query/category filter).
    pub fn functions_browser_mut(&mut self) -> &mut FunctionBrowser {
        &mut self.functions_browser
    }

    /// Whether the toggleable All Functions side panel is open.
    pub fn functions_browser_open(&self) -> bool {
        self.functions_browser.is_open()
    }

    /// Open the All Functions side panel.
    pub fn open_functions_browser(&mut self) {
        self.functions_browser.open();
    }

    /// Close the All Functions side panel.
    pub fn close_functions_browser(&mut self) {
        self.functions_browser.close();
    }

    /// Toggle the All Functions side panel.
    pub fn toggle_functions_browser(&mut self) {
        self.functions_browser.toggle();
    }

    /// Insert a registered built-in function call template into the active
    /// math region (creating one if needed), or as text in an active text
    /// region.
    pub fn insert_function_from_browser(&mut self, name: &str) -> bool {
        let Some(doc) = mathcrab_core::function_doc(name) else {
            return false;
        };
        let arity = functions_browser::signature_arity(doc.signature);
        if self.active_math_editing() {
            self.insert_function_call_template(doc.name, arity);
            true
        } else if self.editor.is_editing() {
            let template = functions_browser::insertion_text(doc);
            self.editor.insert_text(&template);
            if self.editor.dirty() {
                self.document.mark_dirty();
            }
            self.flush_editor_journal();
            true
        } else if self.ensure_active_math_region() {
            self.insert_function_call_template(doc.name, arity);
            true
        } else {
            false
        }
    }

    fn insert_function_call_template(&mut self, name: &str, arity: usize) {
        self.apply_math_text(name);
        self.apply_math_action(MathEditAction::InsertChar('('));
        for _ in 1..arity.max(1) {
            self.apply_math_action(MathEditAction::InsertChar(','));
        }
        let focused = self
            .struct_editor
            .as_mut()
            .is_some_and(|(_, se)| se.focus_first_call_argument());
        if focused {
            self.sync_struct_editor_to_session();
        }
    }

    fn next_free_insert_position(&self) -> (usize, mathcrab_document::Position) {
        if let Some(point) = self.insertion_point() {
            return (point.page, point.pos);
        }
        let page = self
            .current_page
            .min(self.document.worksheet.pages.len().saturating_sub(1));
        let margins = self.preferences.page_setup.margins.sanitized();
        let page_height = self
            .document
            .worksheet
            .pages
            .get(page)
            .map_or(792.0, |page| page.height);
        let mut y = margins.top.max(72.0);
        for region in &self.sheet.document_regions {
            if region.page == page {
                y = y.max(region.pos.y + region.bounds.height + 10.0);
            }
        }
        for region in &self.sheet.regions {
            if region.page == page {
                y = y.max(region.pos.y + region.bounds.height + 10.0);
            }
        }
        (
            page,
            mathcrab_document::Position {
                x: margins.left.max(72.0),
                y: y.min((page_height - 40.0).max(0.0)),
            },
        )
    }

    /// Insert an interactive input control bound to a fresh worksheet variable.
    pub fn insert_input_control(&mut self, tool: InputControlTool) -> Option<u64> {
        self.finish_editing();
        self.flush_editor_journal();
        let control = match tool {
            InputControlTool::Slider => {
                let variable = controls::unique_control_variable(&self.document.worksheet, "load");
                controls::slider_control(variable, "Load", 0.0, 100.0, 5.0, 25.0, Some("kN"))
            }
            InputControlTool::CheckBox => {
                let variable =
                    controls::unique_control_variable(&self.document.worksheet, "enabled");
                controls::checkbox_control(variable, "Enabled", true, false)
            }
            InputControlTool::ComboBox => {
                let variable =
                    controls::unique_control_variable(&self.document.worksheet, "profile");
                controls::combobox_control(
                    variable,
                    "Beam profile",
                    controls::default_beam_profile_rows(),
                    2,
                )
            }
            InputControlTool::TextBox => {
                let variable =
                    controls::unique_control_variable(&self.document.worksheet, "factor");
                controls::textbox_control(variable, "Factor", "2", None)
            }
            InputControlTool::RadioButton => {
                let variable =
                    controls::unique_control_variable(&self.document.worksheet, "material");
                controls::radiobutton_control(
                    variable,
                    "Material",
                    controls::default_material_options(),
                    0,
                )
            }
        };
        let (page, pos) = self.next_free_insert_position();
        let before = self.capture_snapshot();
        let id = self
            .document
            .worksheet
            .add(pos, RegionKind::Control(control));
        if page > 0 {
            self.document.worksheet.set_region_page(id, page);
        }
        self.model.set_selection(Some(id));
        self.current_page = page;
        self.insertion = None;
        self.finish_structural("insert input control", before);
        self.status_error = None;
        Some(id)
    }

    /// Apply interactive control widget changes and trigger incremental
    /// recalculation of downstream regions.
    ///
    /// Changes on one control are grouped into a single structural undo
    /// transaction: a continuous slider drag commits when the pointer is
    /// released, while click/programmatic edits commit immediately.
    fn apply_control_changes(&mut self, changes: Vec<ControlChange>, pointer_down: bool) {
        if changes.is_empty() {
            if !pointer_down {
                self.commit_control_undo();
            }
            return;
        }
        self.flush_editor_journal();
        let mut changed = false;
        for change in changes {
            let id = change.region_id();
            if self
                .control_edit_before
                .as_ref()
                .is_some_and(|(pending_id, _)| *pending_id != id)
            {
                self.commit_control_undo();
            }
            if self.control_edit_before.is_none() {
                self.control_edit_before = Some((id, self.capture_snapshot()));
            }
            changed |= match change {
                ControlChange::Slider(id, value) => {
                    controls::set_slider_value(&mut self.document.worksheet, id, value)
                }
                ControlChange::CheckBox(id, checked) => {
                    controls::set_checkbox_checked(&mut self.document.worksheet, id, checked)
                }
                ControlChange::ComboBox(id, selected) => {
                    controls::set_combobox_selected(&mut self.document.worksheet, id, selected)
                }
                ControlChange::TextBox(id, text) => {
                    controls::set_textbox_text(&mut self.document.worksheet, id, text)
                }
                ControlChange::RadioButton(id, selected) => {
                    controls::set_radiobutton_selected(&mut self.document.worksheet, id, selected)
                }
            };
        }
        if changed {
            self.document.mark_dirty();
            self.structure_revision = self.structure_revision.wrapping_add(1);
            self.sync_sheet_if_needed();
        }
        if !pointer_down {
            self.commit_control_undo();
        }
    }

    /// Finish the pending interactive-control edit as one structural undo
    /// transaction when the worksheet actually changed.
    fn commit_control_undo(&mut self) {
        let Some((_, before)) = self.control_edit_before.take() else {
            return;
        };
        let after = self.capture_snapshot();
        if before.worksheet == after.worksheet && before.editor == after.editor {
            return;
        }
        self.history.record_structural(StructuralTransaction {
            label: "adjust input control".to_string(),
            before,
            after,
        });
        self.history.break_coalescing();
    }

    /// Insert a Type-2 Data Import definition region (`READCSV` or `READEXCEL`)
    /// referencing a file inside the worksheet folder.
    pub fn insert_data_import_from_path(
        &mut self,
        kind: DataImportKind,
        path: &Path,
    ) -> Option<u64> {
        self.finish_editing();
        self.flush_editor_journal();
        let relative = match controls::relative_worksheet_path(path, self.document.path.as_deref())
        {
            Ok(relative) => relative,
            Err(error) => {
                self.status_notice = None;
                self.status_error = Some(format!("Data import failed: {error}"));
                return None;
            }
        };
        let variable =
            controls::unique_control_variable(&self.document.worksheet, kind.default_variable());
        let statement = controls::data_import_statement(kind, &relative, &variable);
        let (page, pos) = self.next_free_insert_position();
        let before = self.capture_snapshot();
        let id = self
            .document
            .worksheet
            .add(pos, RegionKind::Math(statement));
        if page > 0 {
            self.document.worksheet.set_region_page(id, page);
        }
        self.model.set_selection(Some(id));
        self.current_page = page;
        self.insertion = None;
        self.finish_structural("insert data import", before);
        self.status_error = None;
        self.status_notice = Some(format!(
            "Inserted {} definition for {}",
            kind.function_name(),
            relative
        ));
        Some(id)
    }

    fn insert_data_import_with_dialog(&mut self, kind: DataImportKind) {
        let mut dialog =
            rfd::FileDialog::new().add_filter(kind.function_name(), &[kind.extension()]);
        if let Some(parent) = self
            .document
            .path
            .as_deref()
            .and_then(Path::parent)
            .or_else(|| self.document.path.as_deref().and_then(Path::parent))
        {
            dialog = dialog.set_directory(parent);
        }
        if let Some(path) = dialog.pick_file() {
            self.insert_data_import_from_path(kind, &path);
        }
    }

    /// Insert an Include Worksheet region referencing a `.mcrab` file inside
    /// the worksheet folder.
    pub fn insert_include_from_path(&mut self, path: &Path) -> Option<u64> {
        let is_mcrab = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("mcrab"));
        if !is_mcrab {
            self.status_notice = None;
            self.status_error = Some(format!(
                "Include worksheet must be a .mcrab file: {}",
                path.display()
            ));
            return None;
        }
        self.finish_editing();
        self.flush_editor_journal();
        let relative = match controls::relative_worksheet_path(path, self.document.path.as_deref())
        {
            Ok(relative) => relative,
            Err(error) => {
                self.status_notice = None;
                self.status_error = Some(format!("Include worksheet failed: {error}"));
                return None;
            }
        };
        let (page, pos) = self.next_free_insert_position();
        let before = self.capture_snapshot();
        let id = match document_regions::insert_include(
            &mut self.document.worksheet,
            page,
            pos,
            relative.clone(),
        ) {
            Some(id) => id,
            None => {
                self.status_notice = None;
                self.status_error = Some(format!("Invalid include path: {relative}"));
                return None;
            }
        };
        self.model.set_selection(Some(id));
        self.current_page = page;
        self.insertion = None;
        self.finish_structural("insert include worksheet", before);
        self.status_error = None;
        self.status_notice = Some(format!("Included worksheet: {relative}"));
        Some(id)
    }

    fn insert_include_with_dialog(&mut self) {
        let mut dialog = rfd::FileDialog::new().add_filter("Mathcrab worksheet", &["mcrab"]);
        if let Some(parent) = self.document.path.as_deref().and_then(Path::parent) {
            dialog = dialog.set_directory(parent);
        }
        if let Some(path) = dialog.pick_file() {
            self.insert_include_from_path(&path);
        }
    }

    /// Reload included worksheet definitions and recalculate downstream
    /// regions from disk.
    pub fn reload_includes(&mut self) {
        self.force_recalculate();
        self.status_notice = Some("Reloaded included worksheets".to_string());
    }

    fn locked_area_blocks(&self, region_id: u64) -> bool {
        let direct_locked = document_regions::find_region(&self.document.worksheet, region_id)
            .is_some_and(|region| matches!(&region.kind, RegionKind::Area(area) if area.locked));
        direct_locked
            || document_regions::ancestor_areas(&self.document.worksheet, region_id)
                .into_iter()
                .any(|area_id| {
                    self.document.worksheet.region(area_id).is_some_and(
                        |region| matches!(&region.kind, RegionKind::Area(area) if area.locked),
                    )
                })
    }

    /// Toggle `show_border` on the selected region.
    pub fn toggle_show_border_selected(&mut self) -> bool {
        let Some(id) = self.model.selected_region else {
            return false;
        };
        if document_regions::find_region(&self.document.worksheet, id).is_none() {
            return false;
        }
        if self.locked_area_blocks(id) {
            self.status_notice = Some("Area is locked".to_string());
            return false;
        }
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        if document_regions::toggle_region_show_border(&mut self.document.worksheet, id).is_none() {
            return false;
        }
        self.finish_structural("toggle region border", before)
    }

    /// Open the input-table editor for region `region_id`.
    pub fn open_table_editor(&mut self, region_id: u64) -> bool {
        let Some(draft) =
            document_regions::table_clone_for_edit(&self.document.worksheet, region_id)
        else {
            return false;
        };
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        self.table_editor = Some(TableEditorState {
            region_id,
            draft,
            before,
        });
        true
    }

    /// Replace the table editor draft with an updated table (validating).
    pub fn update_table_editor_draft(&mut self, draft: TableData) -> bool {
        let Some(editor) = &mut self.table_editor else {
            return false;
        };
        editor.draft = draft;
        true
    }

    /// Apply the table editor draft as one structural undo step.
    pub fn apply_table_editor(&mut self) -> bool {
        let Some(editor) = self.table_editor.take() else {
            return false;
        };
        if !document_regions::replace_table_data(
            &mut self.document.worksheet,
            editor.region_id,
            editor.draft.clone(),
        ) {
            self.status_error = Some(
                "Invalid input table: check column names, units and numeric cells".to_string(),
            );
            self.table_editor = Some(editor);
            return false;
        }
        self.finish_structural("edit input table", editor.before)
    }

    /// Cancel the input-table editor without applying changes.
    pub fn cancel_table_editor(&mut self) -> bool {
        self.table_editor.take().is_some()
    }

    /// Align the current multi-selection to an edge.
    pub fn align_selected(&mut self, edge: AlignmentEdge) -> ArrangeReport {
        let ids = self.selected_ids();
        if ids.len() < 2 {
            return ArrangeReport::default();
        }
        self.finish_editing();
        self.flush_editor_journal();
        let bounds = self.sheet.bounds_map();
        let before = self.capture_snapshot();
        let report = align_regions(&mut self.document.worksheet, &ids, edge, &bounds);
        if report.changed() {
            self.finish_structural(edge.label(), before);
        }
        report
    }

    /// Separate overlapping regions in the current multi-selection.
    pub fn separate_selected(&mut self, axis: SeparationAxis) -> ArrangeReport {
        let ids = self.selected_ids();
        if ids.len() < 2 {
            return ArrangeReport::default();
        }
        self.finish_editing();
        self.flush_editor_journal();
        let bounds = self.sheet.bounds_map();
        let before = self.capture_snapshot();
        let report = separate_regions(
            &mut self.document.worksheet,
            &ids,
            axis,
            crate::region_arrange::SEPARATION_GAP_PT,
            &bounds,
        );
        if report.changed() {
            self.finish_structural(axis.label(), before);
        }
        report
    }

    /// Toggle Auto Calculation enabled.
    pub fn set_auto_calculation(&mut self, enabled: bool) -> bool {
        if self.document.worksheet.calculation.auto_recalculate == enabled {
            return false;
        }
        self.mutate_document("auto calculation", |worksheet| {
            worksheet.calculation.auto_recalculate = enabled;
            true
        })
    }

    /// Toggle automatic calculation.
    pub fn toggle_auto_calculation(&mut self) -> bool {
        let next = !self.document.worksheet.calculation.auto_recalculate;
        self.set_auto_calculation(next)
    }

    /// Toggle `disable_calc` for the selected region.
    pub fn toggle_disable_selected_region(&mut self) -> bool {
        let Some(id) = self.model.selected_region else {
            return false;
        };
        if document_regions::find_region(&self.document.worksheet, id).is_none() {
            return false;
        }
        if self.locked_area_blocks(id) {
            self.status_notice = Some("Area is locked".to_string());
            return false;
        }
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        if document_regions::toggle_region_disable_calc(&mut self.document.worksheet, id).is_none()
        {
            return false;
        }
        self.finish_structural("toggle disable region", before)
    }

    /// Whether the primary selected region is disabled from calculation.
    pub fn selected_region_disabled(&self) -> bool {
        self.model
            .selected_region
            .and_then(|id| document_regions::find_region(&self.document.worksheet, id))
            .is_some_and(|region| region.disable_calc)
    }

    /// Stop/cancel all pending calculations without discarding cached results.
    pub fn stop_all_calculations(&mut self) {
        self.evaluator.cancel_pending();
        self.structure_revision = self.structure_revision.wrapping_add(1);
        self.last_structure_revision = self.structure_revision;
        self.rebuild_sheet(false);
        self.status_notice = Some("All calculations stopped".to_string());
    }

    /// Set worksheet array `ORIGIN` (typically `0` or `1`).
    pub fn set_origin(&mut self, origin: i32) -> bool {
        if self.document.worksheet.calculation.origin == origin {
            return false;
        }
        self.mutate_document("worksheet origin", |worksheet| {
            worksheet.calculation.origin = origin;
            true
        })
    }

    /// Set worksheet convergence tolerance `TOL` (clamped to `0..=1`).
    pub fn set_tol(&mut self, tol: f64) -> bool {
        let tol = clamp_tolerance_ui(tol);
        if (self.document.worksheet.calculation.tol - tol).abs() <= f64::EPSILON {
            return false;
        }
        self.mutate_document("worksheet TOL", |worksheet| {
            worksheet.calculation.tol = tol;
            true
        })
    }

    /// Set worksheet constraint tolerance `CTOL` (clamped to `0..=1`).
    pub fn set_ctol(&mut self, ctol: f64) -> bool {
        let ctol = clamp_tolerance_ui(ctol);
        if (self.document.worksheet.calculation.ctol - ctol).abs() <= f64::EPSILON {
            return false;
        }
        self.mutate_document("worksheet CTOL", |worksheet| {
            worksheet.calculation.ctol = ctol;
            true
        })
    }

    /// Set deterministic random seed.
    pub fn set_random_seed(&mut self, seed: u64) -> bool {
        if self.document.worksheet.calculation.random_seed == seed {
            return false;
        }
        self.mutate_document("random seed", |worksheet| {
            worksheet.calculation.random_seed = seed;
            true
        })
    }

    /// Toggle strict singularity checking.
    pub fn set_strict_singularity(&mut self, strict: bool) -> bool {
        if self.document.worksheet.calculation.strict_singularity_check == strict {
            return false;
        }
        self.mutate_document("strict singularity", |worksheet| {
            worksheet.calculation.strict_singularity_check = strict;
            true
        })
    }

    /// Toggle units/constants in symbolic evaluation (both persisted fields).
    pub fn set_units_constants_in_symbolics(&mut self, enabled: bool) -> bool {
        let calculation = &self.document.worksheet.calculation;
        if calculation.units_in_symbolics == enabled
            && calculation.constants_in_symbolics == enabled
        {
            return false;
        }
        self.mutate_document("symbolic units/constants", |worksheet| {
            worksheet.calculation.units_in_symbolics = enabled;
            worksheet.calculation.constants_in_symbolics = enabled;
            true
        })
    }

    /// Select the worksheet unit system (`SI`, `USCS`, `CGS`, `Custom`).
    pub fn set_unit_system(&mut self, setting: UnitSystemSetting) -> bool {
        self.mutate_document("unit system", |worksheet| {
            setting.apply_to_worksheet(worksheet)
        })
    }

    /// Current worksheet unit-system selection.
    pub fn unit_system(&self) -> UnitSystemSetting {
        UnitSystemSetting::from_worksheet(&self.document.worksheet)
    }

    /// Failing region ids in worksheet reading order.
    pub fn error_region_ids(&self) -> Vec<u64> {
        let disabled = document_regions::disabled_region_ids(&self.document.worksheet);
        let solve_children = document_regions::solve_block_child_ids(&self.document.worksheet);
        let mut errors = Vec::new();
        for region in self.document.worksheet.evaluation_order() {
            if disabled.contains(&region.id) || solve_children.contains(&region.id) {
                continue;
            }
            match &region.kind {
                RegionKind::Math(_) => {
                    let parse_error = self
                        .editor
                        .region_parse_state(region.id)
                        .and_then(ParseState::diagnostic)
                        .is_some();
                    let state_error = self
                        .evaluator
                        .state(region.id)
                        .is_some_and(RegionState::is_error);
                    let raw_error = matches!(
                        self.evaluator.raw_result(region.id),
                        Some(Err(_)) | Some(Ok(Value::Error(_)))
                    );
                    let outcome_error = self
                        .sheet
                        .regions
                        .iter()
                        .find(|item| item.id == region.id)
                        .and_then(|item| match &item.kind {
                            RegionDisplayKind::Math { outcome, .. } => {
                                outcome.as_ref().map(EvalOutcome::is_error).or_else(|| {
                                    outcome
                                        .as_ref()
                                        .map(EvalOutcome::stale_was_error)
                                        .filter(|flag| *flag)
                                })
                            }
                            RegionDisplayKind::Text { .. }
                            | RegionDisplayKind::RichText { .. }
                            | RegionDisplayKind::Plot { .. } => None,
                        })
                        .unwrap_or(false);
                    if parse_error || state_error || raw_error || outcome_error {
                        errors.push(region.id);
                    }
                }
                RegionKind::SolveBlock(_) => {
                    if let Some(document_region) = self.sheet.document_region(region.id)
                        && let DocumentRegionKind::SolveBlock {
                            result: Some(Err(_)),
                            ..
                        } = &document_region.kind
                    {
                        errors.push(region.id);
                    }
                }
                _ => {}
            }
        }
        errors
    }

    /// Navigate failing regions (`First/Previous/Next/Last Error`), expanding
    /// collapsed areas and focusing the target region.
    pub fn navigate_error(&mut self, navigation: ErrorNavigation) -> Option<u64> {
        self.finish_editing();
        let errors = self.error_region_ids();
        self.error_trace.refresh(errors);
        let target = self.error_trace.navigate(navigation)?;
        let top = document_regions::top_level_region_id(&self.document.worksheet, target)?;
        if document_regions::ancestor_areas(&self.document.worksheet, target)
            .iter()
            .any(|area_id| {
                self.document.worksheet.region(*area_id).is_some_and(
                    |region| matches!(&region.kind, RegionKind::Area(area) if area.collapsed),
                )
            })
        {
            self.flush_editor_journal();
            let before = self.capture_snapshot();
            if document_regions::expand_ancestors_for_region(&mut self.document.worksheet, target) {
                self.finish_structural("expand area for error", before);
            }
        }
        self.model.set_selection(Some(target));
        self.current_page = self
            .sheet
            .regions
            .iter()
            .find(|region| region.id == target)
            .map(|region| region.page)
            .or_else(|| self.document.worksheet.region_page(top))
            .unwrap_or(self.current_page);
        self.pending_region_focus = Some(target);
        self.status_notice = None;
        Some(target)
    }

    fn start_editing_region(&mut self, region_id: u64) -> bool {
        if self.plot_field_edit.is_some() {
            self.finish_plot_field_edit();
        }
        let Some(region) = document_regions::find_region(&self.document.worksheet, region_id)
        else {
            return false;
        };
        match &region.kind {
            RegionKind::Math(_) => {
                if self.editor.open_region(&self.document.worksheet, region_id) {
                    self.init_struct_editor_for(region_id);
                    self.history.break_coalescing();
                    return true;
                }
                false
            }
            RegionKind::Text(_) => {
                if self
                    .editor
                    .open_text_region(&self.document.worksheet, region_id)
                {
                    self.struct_editor = None;
                    self.active_slot_map = None;
                    self.history.break_coalescing();
                    return true;
                }
                false
            }
            RegionKind::RichText(_) => {
                if self
                    .editor
                    .open_rich_text_region(&self.document.worksheet, region_id)
                {
                    self.struct_editor = None;
                    self.active_slot_map = None;
                    self.history.break_coalescing();
                    return true;
                }
                false
            }
            RegionKind::Table(_) => self.open_table_editor(region_id),
            _ => false,
        }
    }

    fn active_rich_text_editing(&self) -> bool {
        self.editor
            .active_region()
            .is_some_and(|region_id| self.editor.region_is_rich_text(region_id))
    }

    /// Apply a live rich text edit with a unified app-level undo snapshot.
    fn apply_rich_edit(
        &mut self,
        label: &str,
        edit: impl FnOnce(&mut RichTextEditor) -> bool,
    ) -> bool {
        if !self.active_rich_text_editing() {
            return false;
        }
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let region_id = self.editor.active_region();
        let mut changed = false;
        if let Some(editor) = self.editor.active_rich_text_editor_mut() {
            changed = edit(editor);
        }
        if !changed {
            return false;
        }
        if let Some(region_id) = region_id {
            self.editor.touch_rich_text_region(region_id);
        }
        self.document.mark_dirty();
        self.finish_structural(label, before);
        self.structure_revision = self.structure_revision.wrapping_add(1);
        self.sync_sheet_if_needed();
        true
    }

    /// Run a state-only rich text edit (caret movement, entering/leaving
    /// inline math editing) without recording a worksheet undo transaction.
    fn mutate_active_rich_editor(
        &mut self,
        edit: impl FnOnce(&mut RichTextEditor) -> bool,
    ) -> bool {
        if !self.active_rich_text_editing() {
            return false;
        }
        let Some(editor) = self.editor.active_rich_text_editor_mut() else {
            return false;
        };
        edit(editor)
    }

    /// Commit any active inline embedded math edit as a state-only transition
    /// (mode change without a worksheet undo transaction), refreshing the
    /// rendered sheet so incomplete placeholder trees remain visible.
    fn commit_active_embedded_edit(&mut self) -> bool {
        let Some(region_id) = self.editor.active_region() else {
            return false;
        };
        if !self.editor.region_is_rich_text(region_id) {
            return false;
        }
        let Some(editor) = self.editor.region_rich_text_editor_mut(region_id) else {
            return false;
        };
        let Some(embedded_id) = editor.embedded_edit().map(|edit| edit.id) else {
            return false;
        };
        let before = editor
            .document()
            .embedded_math()
            .find(|item| item.id == embedded_id)
            .map(|item| item.statement.clone());
        let committed = editor.commit_embedded_edit();
        let after = editor
            .document()
            .embedded_math()
            .find(|item| item.id == embedded_id)
            .map(|item| item.statement.clone());
        if committed && before != after {
            self.editor.touch_rich_text_region(region_id);
            self.document.mark_dirty();
            self.structure_revision = self.structure_revision.wrapping_add(1);
        }
        committed
    }

    fn apply_embedded_math_edit_action(&mut self, action: MathEditAction) -> bool {
        self.apply_rich_edit("edit embedded math", |editor| {
            editor.apply_embedded_math_action(action.clone())
        })
    }

    fn apply_embedded_math_edit_text(&mut self, text: &str) -> bool {
        self.apply_rich_edit("edit embedded math", |editor| {
            editor.apply_embedded_math_text(text)
        })
    }

    fn apply_text_format_action(&mut self, action: TextFormatAction) -> bool {
        if !self.active_rich_text_editing() {
            self.status_error =
                Some("Select or edit a rich text box to apply text formatting".to_string());
            return false;
        }
        let label = action.label();
        self.apply_rich_edit(label, |editor| editor.apply_action(&action))
    }

    fn next_region_or_embedded_id(&self) -> u64 {
        let mut next_id = next_worksheet_content_id(&self.document.worksheet);
        for region in self.document.worksheet.evaluation_order() {
            if let Some(document) = self.editor.region_rich_text_document(region.id) {
                for embedded in document.embedded_math() {
                    next_id = next_id.max(embedded.id.saturating_add(1));
                }
            }
        }
        next_id
    }

    fn insert_rich_embedded_math(&mut self) -> bool {
        if !self.active_rich_text_editing() {
            return false;
        }
        let id = self.next_region_or_embedded_id();
        self.document.worksheet.reserve_id_through(id);
        self.apply_rich_edit("insert embedded math", move |editor| {
            editor.insert_empty_embedded_math(id, Statement::Evaluate(Expr::Number(0.0)))
        })
    }

    fn open_hyperlink_dialog(&mut self) -> bool {
        if !self.active_rich_text_editing() {
            self.status_error =
                Some("Select or edit a rich text box to insert a hyperlink".to_string());
            return false;
        }
        let Some(region_id) = self.editor.active_region() else {
            return false;
        };
        self.commit_active_embedded_edit();
        let dialog = {
            let link_target = self
                .editor
                .active_rich_text_editor_mut()
                .and_then(|editor| {
                    editor.hyperlink_edit_target().map(|(url, start, end)| {
                        editor.set_selection(start, end);
                        (url, editor.selected_text())
                    })
                });
            match link_target {
                Some((url, text)) => HyperlinkDialog::new_edit(&url, &text),
                None => {
                    let context = self
                        .editor
                        .active_rich_text_editor()
                        .map(RichTextEditor::selected_text)
                        .unwrap_or_default();
                    HyperlinkDialog::new_insert(&context)
                }
            }
        };
        self.hyperlink_dialog = Some(HyperlinkDialogState {
            region_id,
            dialog,
            focus_address: true,
        });
        true
    }

    fn open_find_panel(&mut self, replace_mode: bool) {
        self.find_open = true;
        self.find_field_focus = Some(if replace_mode {
            FindField::Replace
        } else {
            FindField::Find
        });
        self.find_status_message = None;
        if self.find_text.is_empty()
            && let Some(editor) = self.editor.active_rich_text_editor()
        {
            let selected = editor.selected_text();
            if !selected.is_empty() && !selected.contains('\n') {
                self.find_text = selected;
            }
        }
        self.find_last_revision = u64::MAX;
    }

    fn refresh_find_matches(&mut self) {
        if !self.find_open {
            return;
        }
        self.find_state.query = FindReplaceQuery::replace(
            self.find_text.clone(),
            self.find_replace_text.clone(),
            self.find_options,
        );
        self.find_state
            .refresh(&self.document.worksheet, Some(&self.editor));
        self.find_last_revision = self.editor.revision();
        self.find_last_structure_revision = self.structure_revision;
    }

    fn focus_find_match(&mut self, matched: &FindMatch) {
        let region_id = matched.region_id();
        self.model.selected_region = Some(region_id);
        if let Some(page) = self.document.worksheet.region_page(region_id) {
            self.current_page = page;
        }
        let location = matched.location;
        if self.active_rich_text_editing()
            && let MatchLocation::RichText {
                region_id: match_region,
                paragraph,
                start,
                end,
            } = location
            && match_region == self.editor.active_region().unwrap_or(u64::MAX)
            && let Some(editor) = self.editor.active_rich_text_editor_mut()
        {
            editor.set_selection(
                RichTextPosition::new(paragraph, start),
                RichTextPosition::new(paragraph, end),
            );
        }
    }

    fn show_find_panel(&mut self, ctx: &egui::Context) {
        if !self.find_open {
            return;
        }
        let query_changed = self.find_state.query.find_text != self.find_text
            || self.find_state.query.replace_text.as_deref()
                != Some(self.find_replace_text.as_str())
            || self.find_state.query.options != self.find_options;
        if query_changed
            || self.find_last_revision != self.editor.revision()
            || self.find_last_structure_revision != self.structure_revision
        {
            self.refresh_find_matches();
        }
        let mut close = false;
        let mut find_next = false;
        let mut find_previous = false;
        let mut do_replace = false;
        let mut do_replace_all = false;
        let window = egui::Window::new("Find & Replace")
            .id(egui::Id::unique("mathcrab-find-replace"))
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .anchor(egui::Align2::RIGHT_TOP, [-18.0, 118.0])
            .default_width(430.0);
        window.show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Find & Replace").strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button("Close")
                        .on_hover_text("Close Find & Replace (Esc)")
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
            ui.separator();
            let find_focused = self.find_field_focused;
            let mut focus_find = false;
            let mut focus_replace = false;
            ui.horizontal(|ui| {
                ui.label("Find:");
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.find_text)
                        .id(egui::Id::unique("mathcrab-find-input"))
                        .hint_text("Find text or math")
                        .desired_width(300.0),
                );
                if self.find_field_focus == Some(FindField::Find) {
                    response.request_focus();
                    self.find_field_focus = None;
                }
                if response.has_focus() {
                    focus_find = true;
                }
                if response.changed() {
                    self.find_status_message = None;
                }
                if response.has_focus() && ctx.input(|input| input.key_pressed(egui::Key::Enter)) {
                    if ctx.input(|input| input.modifiers.shift) {
                        find_previous = true;
                    } else {
                        find_next = true;
                    }
                }
                if response.has_focus() && ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label("Replace:");
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.find_replace_text)
                        .id(egui::Id::unique("mathcrab-replace-input"))
                        .hint_text("Replace with")
                        .desired_width(300.0),
                );
                if self.find_field_focus == Some(FindField::Replace) {
                    response.request_focus();
                    self.find_field_focus = None;
                }
                if response.has_focus() {
                    focus_replace = true;
                }
                if response.changed() {
                    self.find_status_message = None;
                }
                if response.has_focus() && ctx.input(|input| input.key_pressed(egui::Key::Enter)) {
                    do_replace = true;
                }
                if response.has_focus() && ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
            });
            self.find_field_focused = focus_find || focus_replace;
            let _ = find_focused;
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.find_options.match_case, "Match case");
                ui.checkbox(&mut self.find_options.whole_word_only, "Whole word");
                ui.checkbox(&mut self.find_options.find_in_math, "Find in math");
                ui.checkbox(&mut self.find_options.find_in_text, "Find in text");
                ui.checkbox(&mut self.find_options.highlight_all, "Highlight all");
            });
            ui.horizontal(|ui| {
                if ui
                    .button("Previous")
                    .on_hover_text("Previous match (Shift+Enter)")
                    .clicked()
                {
                    find_previous = true;
                }
                if ui
                    .button("Next")
                    .on_hover_text("Next match (Enter)")
                    .clicked()
                {
                    find_next = true;
                }
                if ui
                    .button("Replace")
                    .on_hover_text("Replace current match")
                    .clicked()
                {
                    do_replace = true;
                }
                if ui
                    .button("Replace All")
                    .on_hover_text("Replace all matches (undoable)")
                    .clicked()
                {
                    do_replace_all = true;
                }
            });
            let status = if self.find_text.is_empty() {
                "Enter text to find".to_string()
            } else if self.find_state.match_count() == 0 {
                "No matches".to_string()
            } else if let Some(current) = self.find_state.current {
                format!(
                    "{} match(es) · {} of {}",
                    self.find_state.match_count(),
                    current + 1,
                    self.find_state.match_count()
                )
            } else {
                format!("{} match(es)", self.find_state.match_count())
            };
            if let Some(message) = &self.find_status_message {
                ui.label(egui::RichText::new(message).strong());
            }
            ui.label(egui::RichText::new(status).weak());
        });
        if close {
            self.find_open = false;
            self.find_field_focused = false;
            self.find_field_focus = None;
            return;
        }
        if find_next {
            if let Some(index) = self
                .find_state
                .find_next(&self.document.worksheet, Some(&self.editor))
                && let Some(matched) = self.find_state.matches.get(index).cloned()
            {
                self.focus_find_match(&matched);
            }
            self.find_status_message = None;
        }
        if find_previous {
            if let Some(index) = self
                .find_state
                .find_previous(&self.document.worksheet, Some(&self.editor))
                && let Some(matched) = self.find_state.matches.get(index).cloned()
            {
                self.focus_find_match(&matched);
            }
            self.find_status_message = None;
        }
        if do_replace {
            let before = self.capture_snapshot();
            let mut replaced = false;
            let Some(replacement) = self.find_state.query.replace_text.clone() else {
                return;
            };
            let matches = self.find_state.matches.clone();
            let index = self
                .find_state
                .current
                .or_else(|| (!matches.is_empty()).then_some(0));
            if let Some(index) = index
                && let Some(matched) = matches.get(index)
            {
                replaced = apply_replacement(
                    &self.document.worksheet,
                    &mut self.editor,
                    matched.location,
                    &replacement,
                );
                if replaced {
                    self.find_state.current = Some(index);
                }
            }
            if replaced {
                self.document.mark_dirty();
                self.finish_structural("replace", before);
                self.structure_revision = self.structure_revision.wrapping_add(1);
                self.sync_sheet_if_needed();
                self.find_last_revision = u64::MAX;
                self.refresh_find_matches();
                self.find_status_message = Some("Replaced 1 occurrence".to_string());
            } else {
                self.find_status_message = Some("Nothing to replace".to_string());
            }
        }
        if do_replace_all {
            let before = self.capture_snapshot();
            let outcome = replace_all(
                &self.document.worksheet,
                &mut self.editor,
                &self.find_state.query,
            );
            if outcome.replaced > 0 {
                self.document.mark_dirty();
                self.finish_structural("replace all", before);
                self.structure_revision = self.structure_revision.wrapping_add(1);
                self.sync_sheet_if_needed();
                self.find_last_revision = u64::MAX;
                self.refresh_find_matches();
                self.find_status_message = Some(if outcome.skipped > 0 {
                    format!(
                        "Replaced {} occurrence(s), skipped {}",
                        outcome.replaced, outcome.skipped
                    )
                } else {
                    format!("Replaced {} occurrence(s)", outcome.replaced)
                });
            } else if outcome.skipped > 0 {
                self.find_status_message = Some(format!(
                    "No matches replaced ({} invalid replacement(s) skipped)",
                    outcome.skipped
                ));
            } else {
                self.find_status_message = Some("No matches replaced".to_string());
            }
        }
    }

    fn show_hyperlink_dialog(&mut self, ctx: &egui::Context) {
        let Some(state) = self.hyperlink_dialog.as_mut() else {
            return;
        };
        let mut apply = false;
        let mut remove = false;
        let mut cancel = false;
        let mut close = false;
        let mut field_focused = false;
        let mut field_submitted = false;
        egui::Window::new("Hyperlink")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(380.0)
            .show(ctx, |ui| {
                ui.label("Address (URL or #bookmark):");
                let address = ui.add(
                    egui::TextEdit::singleline(&mut state.dialog.url)
                        .id(egui::Id::unique("mathcrab-hyperlink-url"))
                        .hint_text("https://example.com")
                        .desired_width(340.0),
                );
                if state.focus_address {
                    address.request_focus();
                    state.focus_address = false;
                }
                if address.has_focus() {
                    field_focused = true;
                }
                if address.lost_focus() && ctx.input(|input| input.key_pressed(egui::Key::Enter)) {
                    field_submitted = true;
                }
                if address.changed() {
                    state.dialog.error = None;
                }
                ui.label("Text to display:");
                let text = ui.add_enabled(
                    state.dialog.can_edit_text,
                    egui::TextEdit::singleline(&mut state.dialog.text)
                        .id(egui::Id::unique("mathcrab-hyperlink-text"))
                        .hint_text("Text to display")
                        .desired_width(340.0),
                );
                if text.has_focus() {
                    field_focused = true;
                }
                if text.lost_focus() && ctx.input(|input| input.key_pressed(egui::Key::Enter)) {
                    field_submitted = true;
                }
                if let Some(error) = &state.dialog.error {
                    ui.colored_label(egui::Color32::from_rgb(0xb0, 0x1e, 0x1e), error);
                }
                ui.horizontal(|ui| {
                    let apply_label = if state.dialog.original_url.is_some() {
                        "Update"
                    } else {
                        "Insert"
                    };
                    if ui.button(apply_label).clicked() {
                        apply = true;
                    }
                    if state.dialog.original_url.is_some() && ui.button("Remove Link").clicked() {
                        remove = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
                let enter_pressed = ctx.input(|input| input.key_pressed(egui::Key::Enter));
                if field_submitted || (enter_pressed && field_focused) {
                    apply = true;
                }
                if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
            });
        if cancel || close {
            self.hyperlink_dialog = None;
            return;
        }
        if remove {
            let region_id = state.region_id;
            if self.editor.active_region() == Some(region_id) {
                self.apply_rich_edit("remove hyperlink", |editor| editor.remove_hyperlink());
            }
            self.hyperlink_dialog = None;
            return;
        }
        if apply {
            let valid = state.dialog.validate();
            if !valid {
                return;
            }
            let url = state.dialog.url.trim().to_string();
            let text = if state.dialog.text.trim().is_empty() {
                None
            } else {
                Some(state.dialog.text.trim().to_string())
            };
            let operation = state.dialog.operation();
            let region_id = state.region_id;
            let success = if self.editor.active_region() == Some(region_id) {
                match operation {
                    HyperlinkOperation::Delete => {
                        self.apply_rich_edit("remove hyperlink", |editor| editor.remove_hyperlink())
                    }
                    HyperlinkOperation::Insert | HyperlinkOperation::Edit => {
                        let mut error: Option<String> = None;
                        let changed =
                            self.apply_rich_edit("insert hyperlink", |editor| {
                                match editor.apply_hyperlink(&url, text.as_deref()) {
                                    Ok(()) => true,
                                    Err(message) => {
                                        error = Some(message);
                                        false
                                    }
                                }
                            });
                        if let Some(message) = error {
                            if let Some(state) = self.hyperlink_dialog.as_mut() {
                                state.dialog.error = Some(message);
                            }
                            return;
                        }
                        changed
                    }
                    HyperlinkOperation::None => false,
                }
            } else {
                false
            };
            if success {
                self.hyperlink_dialog = None;
            }
        }
    }

    fn start_editing_selected(&mut self) -> bool {
        let Some(region_id) = self.model.selected_region else {
            return false;
        };
        self.start_editing_region(region_id)
    }

    fn finish_editing(&mut self) {
        if let Some(region_id) = self.prune_empty_region_on_exit.take() {
            let is_active_empty_math = self.editor.active_region() == Some(region_id)
                && self.editor.region_is_math(region_id)
                && self
                    .editor
                    .region_source(region_id)
                    .is_none_or(|source| source.trim().is_empty());
            if is_active_empty_math
                && document_regions::find_region(&self.document.worksheet, region_id).is_some()
            {
                let before = self.capture_snapshot();
                if let Some(removed) = document_regions::remove_region_anywhere(
                    &mut self.document.worksheet,
                    region_id,
                ) {
                    let mut ids = vec![removed.id];
                    collect_nested_region_ids(&removed.kind, &mut ids);
                    for id in ids {
                        self.editor.remove_region_source(id);
                    }
                    if self.is_region_selected(region_id) {
                        self.model.clear_selection();
                    }
                    if self.pending_region_focus == Some(region_id) {
                        self.pending_region_focus = None;
                    }
                    self.struct_editor = None;
                    self.struct_select_all = false;
                    let _ = self.finish_structural("remove empty region", before);
                }
            }
        }
        self.commit_control_undo();
        if self.plot_field_edit.is_some() {
            self.finish_plot_field_edit();
        }
        if self.active_rich_text_editing() {
            self.commit_active_embedded_edit();
        }
        self.editor.close_region();
        self.struct_editor = None;
        self.struct_select_all = false;
        self.active_slot_map = None;
        self.active_geometry = None;
        self.active_text_geometry = None;
        self.active_rich_geometry = None;
        self.drag_selection_anchor = None;
        self.rich_drag_anchor = None;
        self.history.break_coalescing();
    }

    fn perform_undo(&mut self) -> bool {
        self.commit_control_undo();
        if self.plot_field_edit.is_some() {
            self.finish_plot_field_edit();
        }
        self.flush_editor_journal();
        let Some(entry) = self.history.undo() else {
            return false;
        };
        let applied = match entry {
            HistoryEntry::Text(tx) => self.editor.restore_region_source_for_history(
                tx.region_id,
                &tx.before_source,
                tx.selection_before,
                true,
            ),
            HistoryEntry::Structural(tx) => {
                self.restore_snapshot(&tx.before);
                true
            }
        };
        if applied {
            if let Some(active_id) = self.editor.active_region()
                && self.editor.region_is_math(active_id)
            {
                self.init_struct_editor_for(active_id);
            }
            self.document.mark_dirty();
            self.history.break_coalescing();
            self.structure_revision = self.structure_revision.wrapping_add(1);
            self.sync_sheet_if_needed();
        }
        applied
    }

    fn perform_redo(&mut self) -> bool {
        self.commit_control_undo();
        if self.plot_field_edit.is_some() {
            self.finish_plot_field_edit();
        }
        self.flush_editor_journal();
        let Some(entry) = self.history.redo() else {
            return false;
        };
        let applied = match entry {
            HistoryEntry::Text(tx) => self.editor.restore_region_source_for_history(
                tx.region_id,
                &tx.after_source,
                tx.selection_after,
                false,
            ),
            HistoryEntry::Structural(tx) => {
                self.restore_snapshot(&tx.after);
                true
            }
        };
        if applied {
            if let Some(active_id) = self.editor.active_region()
                && self.editor.region_is_math(active_id)
            {
                self.init_struct_editor_for(active_id);
            }
            self.document.mark_dirty();
            self.history.break_coalescing();
            self.structure_revision = self.structure_revision.wrapping_add(1);
            self.sync_sheet_if_needed();
        }
        applied
    }

    fn perform_template(&mut self, template: Template) -> bool {
        if self.active_math_editing() {
            let trigger = match template {
                Template::Fraction => '/',
                Template::Power => '^',
                Template::Sqrt => '\\',
                Template::Parentheses => '(',
            };
            let outcome = self.apply_math_action(MathEditAction::InsertChar(trigger));
            return outcome != MathEditOutcome::NoOp;
        }
        if self.editor.insert_template(template) {
            self.document.mark_dirty();
            self.flush_editor_journal();
            true
        } else {
            false
        }
    }

    /// Enter placement mode for a math or text region.
    pub fn begin_placement(&mut self, tool: RegionTool) {
        self.finish_editing();
        self.placement = Some(tool);
        self.status_error = None;
    }

    /// Cancel placement mode without creating a region.
    pub fn cancel_placement(&mut self) {
        self.placement = None;
    }

    /// The insertion point set by clicking empty page space, while it is
    /// live: nothing is selected, nothing is being edited and no placement
    /// tool is waiting for a click.
    pub fn insertion_point(&self) -> Option<InsertionPoint> {
        self.insertion.filter(|point| {
            point.page < self.document.worksheet.pages.len()
                && self.model.selected_region.is_none()
                && !self.editor.is_editing()
                && self.placement.is_none()
        })
    }

    /// Set the insertion point to the grid point nearest `doc_point`, or clear
    /// it when the point is outside every page. Returns the new point.
    pub fn set_insertion_at_doc_point(&mut self, doc_point: Point) -> Option<InsertionPoint> {
        self.insertion = page_at_doc_point(&self.document.worksheet, doc_point).map(|page| {
            let origin = self.sheet.page_origin(page);
            let pos = mathcrab_document::Position {
                x: doc_point.x - origin.x,
                y: doc_point.y - origin.y,
            };
            InsertionPoint {
                page,
                pos: snap_to_grid(&self.document.worksheet, page, pos),
                parent_area: None,
                parent_band: None,
            }
        });
        self.insertion
    }

    /// Start a region at the insertion point from typed text: a leading `"`
    /// starts a text region (Prime convention), anything else a math region.
    fn create_region_from_typing(&mut self, text: &str) -> bool {
        let Some(point) = self.insertion_point() else {
            return false;
        };
        let (tool, rest) = match text.strip_prefix('"') {
            Some(rest) => (RegionTool::RichText, rest),
            None => (RegionTool::Math, text),
        };
        let created = if let Some((block_id, role)) = point.parent_band
            && tool == RegionTool::Math
        {
            self.begin_solve_block_band_edit(block_id, role)
        } else if let Some(area_id) = point.parent_area {
            self.create_area_child_region(area_id, point.page, point.pos, tool)
        } else {
            self.create_region(tool, point.page, point.pos)
        };
        if created.is_none() {
            return false;
        }
        if !rest.is_empty() {
            if tool == RegionTool::Math {
                self.apply_math_text(rest);
            } else {
                self.apply_rich_edit("type", |editor| editor.insert_text(rest));
            }
        }
        true
    }

    /// Create a region on `page` at `pos`, focus it for editing and record one
    /// structural undo transaction.
    pub fn create_region(
        &mut self,
        tool: RegionTool,
        page: usize,
        pos: mathcrab_document::Position,
    ) -> Option<u64> {
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let id = create_region_at(&mut self.document.worksheet, tool, page, pos)?;
        match tool {
            RegionTool::Math => {
                self.editor.register_empty_math_region(id);
                self.editor.open_region(&self.document.worksheet, id);
                self.struct_editor = Some((id, StructEditor::new_empty()));
                self.active_slot_map = None;
                self.prune_empty_region_on_exit = Some(id);
            }
            RegionTool::Text => {
                self.editor.register_text_region(id, "");
                self.editor.open_text_region(&self.document.worksheet, id);
                self.struct_editor = None;
                self.active_slot_map = None;
                self.prune_empty_region_on_exit = None;
            }
            RegionTool::RichText => {
                let document = RichTextDocument::from_plain_text("");
                self.editor.register_rich_text_region(id, &document);
                self.editor
                    .open_rich_text_region(&self.document.worksheet, id);
                self.struct_editor = None;
                self.active_slot_map = None;
                self.prune_empty_region_on_exit = None;
            }
        }
        self.model.set_selection(Some(id));
        self.current_page = page;
        self.placement = None;
        self.insertion = None;
        self.finish_structural("create region", before);
        Some(id)
    }

    /// Create a full-width text block spanning the content width between page
    /// margins (`Ctrl/Cmd+Shift+T`).
    pub fn create_text_block_on_current_page(&mut self) -> Option<u64> {
        let margins = self.effective_margins();
        let (page, y) = if let Some(point) = self.insertion_point() {
            (point.page, point.pos.y)
        } else {
            let count = self.document.worksheet.regions().len() as f32;
            let page = self
                .current_page
                .min(self.document.worksheet.pages.len().saturating_sub(1));
            (page, margins.top.max(72.0) + (count % 12.0) * 28.0)
        };
        let page_width = self
            .document
            .worksheet
            .pages
            .get(page)
            .map_or(612.0, |p| p.width);
        let content_width = (page_width - margins.left - margins.right).max(120.0);
        let pos = mathcrab_document::Position { x: margins.left, y };

        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let id = create_region_at(
            &mut self.document.worksheet,
            RegionTool::RichText,
            page,
            pos,
        )?;
        self.document.worksheet.set_region_size(
            id,
            Some(DocSize {
                width: content_width,
                height: TEXT_LINE_HEIGHT,
            }),
        );
        let document = RichTextDocument::from_plain_text("");
        self.editor.register_rich_text_region(id, &document);
        self.editor
            .open_rich_text_region(&self.document.worksheet, id);
        self.struct_editor = None;
        self.active_slot_map = None;
        self.model.set_selection(Some(id));
        self.current_page = page;
        self.placement = None;
        self.insertion = None;
        self.finish_structural("create text block", before);
        Some(id)
    }

    /// Create a region at a default cascading position on the current page.
    ///
    /// The cascade starts inside the configured page margins (at least 72 pt)
    /// and steps diagonally through the page area.
    pub fn create_region_on_current_page(&mut self, tool: RegionTool) -> Option<u64> {
        if let Some(point) = self.insertion_point() {
            if let Some((block_id, role)) = point.parent_band
                && tool == RegionTool::Math
            {
                return self.begin_solve_block_band_edit(block_id, role);
            }
            if let Some(area_id) = point.parent_area {
                return self.create_area_child_region(area_id, point.page, point.pos, tool);
            }
            return self.create_region(tool, point.page, point.pos);
        }
        let count = self.document.worksheet.regions().len() as f32;
        let margins = self.effective_margins();
        let base_x = margins.left.max(72.0);
        let base_y = margins.top.max(72.0);
        let pos = mathcrab_document::Position {
            x: base_x + (count % 5.0) * 16.0,
            y: base_y + (count % 12.0) * 28.0,
        };
        let page = self
            .current_page
            .min(self.document.worksheet.pages.len().saturating_sub(1));
        self.create_region(tool, page, pos)
    }

    /// Insert a new interactive XY or polar plot at the insertion point, or at
    /// a default cascading position on the current page.
    pub fn create_plot_on_current_page(&mut self, kind: PlotKind) -> Option<u64> {
        if let Some(point) = self.insertion_point() {
            return self.create_plot(kind, point.page, point.pos);
        }
        let count = self.document.worksheet.regions().len() as f32;
        let margins = self.effective_margins();
        let (default_w, default_h) = plot_ui::default_plot_size(kind);
        let page = self
            .current_page
            .min(self.document.worksheet.pages.len().saturating_sub(1));
        let (page_w, page_h) = self
            .document
            .worksheet
            .pages
            .get(page)
            .map_or((612.0, 792.0), |p| (p.width, p.height));
        let base_x = margins.left.max(72.0);
        let base_y = margins.top.max(72.0);
        let pos = mathcrab_document::Position {
            x: (base_x + (count % 4.0) * 16.0)
                .clamp(0.0, (page_w - default_w - 2.0 * REGION_PADDING).max(0.0)),
            y: (base_y + (count % 8.0) * 24.0)
                .clamp(0.0, (page_h - default_h - 2.0 * REGION_PADDING).max(0.0)),
        };
        self.create_plot(kind, page, pos)
    }

    /// Create a plot region of `kind` on `page` at `pos`, select it and focus
    /// its first inline Y/r expression placeholder.
    pub fn create_plot(
        &mut self,
        kind: PlotKind,
        page: usize,
        pos: mathcrab_document::Position,
    ) -> Option<u64> {
        self.finish_plot_field_edit();
        self.finish_editing();
        self.flush_editor_journal();
        if page >= self.document.worksheet.pages.len() {
            return None;
        }
        let before = self.capture_snapshot();
        let (default_w, default_h) = plot_ui::default_plot_size(kind);
        let clamped = clamp_position_to_page(
            &self.document.worksheet,
            page,
            pos,
            crate::domain::Size {
                width: default_w + 2.0 * REGION_PADDING,
                height: default_h + 2.0 * REGION_PADDING,
            },
        );
        let plot = match kind {
            PlotKind::Xy => PlotRegion::xy(),
            PlotKind::Polar => PlotRegion::polar(),
            PlotKind::Contour => PlotRegion::contour(),
            PlotKind::Plot3D => PlotRegion::plot3d(),
        };
        let id = self
            .document
            .worksheet
            .add(clamped, mathcrab_document::RegionKind::Plot(plot));
        if page > 0 {
            self.document.worksheet.set_region_page(id, page);
        }
        self.document.worksheet.set_region_size(
            id,
            Some(DocSize {
                width: default_w,
                height: default_h,
            }),
        );
        self.model.selected_region = Some(id);
        self.current_page = page;
        self.placement = None;
        self.insertion = None;
        self.plot_active_trace = 0;
        self.finish_structural("create plot", before);
        let _ = self.begin_plot_field_edit(id, PlotFieldId::TraceY(0));
        Some(id)
    }

    /// Begin editing one inline plot expression placeholder.
    pub fn begin_plot_field_edit(&mut self, region_id: u64, field: PlotFieldId) -> bool {
        let Some(region) = self.document.worksheet.region(region_id) else {
            return false;
        };
        let mathcrab_document::RegionKind::Plot(plot) = &region.kind else {
            return false;
        };
        let original = plot_ui::field_value(plot, field);
        if self.plot_field_edit.is_some() {
            self.finish_plot_field_edit();
        }
        if self.editor.is_editing() {
            self.finish_editing();
        }
        let before = self.capture_snapshot();
        let mut buffer = EditBuffer::from_source(&original);
        buffer.set_caret(original.len());
        self.plot_field_edit = Some(PlotFieldEdit {
            region_id,
            field,
            before,
            buffer,
            original,
            changed: false,
        });
        self.model.selected_region = Some(region_id);
        if let Some(page) = self.document.worksheet.region_page(region_id) {
            self.current_page = page;
        }
        if let PlotFieldId::TraceY(index) = field {
            self.plot_active_trace = index;
        }
        self.history.break_coalescing();
        true
    }

    fn apply_plot_field_value(&mut self, region_id: u64, field: PlotFieldId, value: &str) {
        let Some(region) = self.document.worksheet.region_mut(region_id) else {
            return;
        };
        let mathcrab_document::RegionKind::Plot(plot) = &mut region.kind else {
            return;
        };
        plot_ui::set_field_value(plot, field, value);
        self.structure_revision = self.structure_revision.wrapping_add(1);
        self.sync_sheet_if_needed();
        self.document.mark_dirty();
    }

    fn sync_plot_field_edit(&mut self) {
        let Some((region_id, field, value)) = self
            .plot_field_edit
            .as_ref()
            .map(|edit| (edit.region_id, edit.field, edit.buffer.text().to_string()))
        else {
            return;
        };
        if let Some(edit) = self.plot_field_edit.as_mut() {
            edit.changed = value != edit.original;
        }
        self.apply_plot_field_value(region_id, field, &value);
    }

    /// Commit and close the active inline plot placeholder editor, recording
    /// one structural undo transaction when the value changed.
    pub fn finish_plot_field_edit(&mut self) -> bool {
        let Some(edit) = self.plot_field_edit.take() else {
            return false;
        };
        let value = edit.buffer.text().to_string();
        self.apply_plot_field_value(edit.region_id, edit.field, &value);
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
        let mathcrab_document::RegionKind::Plot(plot) = &mut region.kind else {
            return false;
        };
        plot_ui::set_field_value(plot, field, value);
        self.finish_structural("edit plot expression", before)
    }

    fn plot_axis_midpoints(&self, region_id: u64) -> (f64, f64) {
        let Some(region) = self.sheet.regions.iter().find(|r| r.id == region_id) else {
            return (0.0, 0.0);
        };
        let RegionDisplayKind::Plot { plot, render } = &region.kind else {
            return (0.0, 0.0);
        };
        let midpoint = |axis: Option<&mathcrab_plot::ResolvedAxis>, fallback: f64| {
            let Some(axis) = axis else {
                return fallback;
            };
            if axis.spec.scale == AxisScale::Log10 && axis.min > 0.0 && axis.max > 0.0 {
                (axis.min * axis.max).sqrt()
            } else {
                (axis.min + axis.max) * 0.5
            }
        };
        let evaluated = render.evaluated.as_ref();
        let x_axis = evaluated.and_then(|e| e.x_axes.first());
        let y_axis = evaluated.and_then(|e| e.y_axes.first());
        let fallback_x = plot
            .plot
            .x_axes
            .first()
            .and_then(|axis| Some((axis.min? + axis.max?) * 0.5));
        let fallback_y = plot
            .plot
            .y_axes
            .first()
            .and_then(|axis| Some((axis.min? + axis.max?) * 0.5));
        (
            midpoint(x_axis, fallback_x.unwrap_or(0.0)),
            midpoint(y_axis, fallback_y.unwrap_or(0.0)),
        )
    }

    /// Apply one Plots Ribbon action to the active plot region.
    ///
    /// Returns `true` when the action was recognized and handled (including
    /// plot insertion and crosshair toggles).
    pub fn apply_plot_ribbon_action(&mut self, action: RibbonAction) -> bool {
        match action {
            RibbonAction::InsertXyPlot => {
                return self.create_plot_on_current_page(PlotKind::Xy).is_some();
            }
            RibbonAction::InsertPolarPlot => {
                return self.create_plot_on_current_page(PlotKind::Polar).is_some();
            }
            RibbonAction::InsertContourPlot => {
                return self
                    .create_plot_on_current_page(PlotKind::Contour)
                    .is_some();
            }
            RibbonAction::InsertPlot3DPlot => {
                return self.create_plot_on_current_page(PlotKind::Plot3D).is_some();
            }
            RibbonAction::PlotToggleCrosshair => {
                self.plot_crosshair = !self.plot_crosshair;
                return true;
            }
            _ => {}
        }
        let Some(plot_id) = self.active_plot_region_id() else {
            return false;
        };
        self.finish_plot_field_edit();
        self.flush_editor_journal();
        let active_trace = self.active_plot_trace();
        let hover = self
            .plot_hover
            .as_ref()
            .filter(|(id, _)| *id == plot_id)
            .map(|(_, hover)| hover.clone());
        let (mid_x, mid_y) = self.plot_axis_midpoints(plot_id);
        let before = self.capture_snapshot();
        let mut new_active_trace: Option<usize> = None;
        let mut handled = true;
        if let Some(region) = self.document.worksheet.region_mut(plot_id)
            && let mathcrab_document::RegionKind::Plot(plot) = &mut region.kind
        {
            match action {
                RibbonAction::PlotAddTrace => {
                    plot_add_trace(plot);
                    new_active_trace = Some(plot.plot.traces.len().saturating_sub(1));
                }
                RibbonAction::PlotDeleteTrace => {
                    plot_remove_trace(plot, active_trace);
                    new_active_trace =
                        Some(active_trace.min(plot.plot.traces.len().saturating_sub(1)));
                }
                RibbonAction::PlotSetTraceStyle(style) => {
                    let trace = ensure_plot_trace(plot, active_trace);
                    trace.style = style;
                }
                RibbonAction::PlotSetLineStyle(style) => {
                    let trace = ensure_plot_trace(plot, active_trace);
                    trace.line_style = style;
                }
                RibbonAction::PlotSetThickness(thickness)
                    if thickness.is_finite() && thickness > 0.0 =>
                {
                    let trace = ensure_plot_trace(plot, active_trace);
                    trace.thickness = f64::from(thickness);
                }
                RibbonAction::PlotSetSymbol(symbol) => {
                    let trace = ensure_plot_trace(plot, active_trace);
                    trace.symbol = symbol;
                    if trace.style == PlotTraceStyle::Lines
                        || trace.style == PlotTraceStyle::Bar
                        || trace.style == PlotTraceStyle::Step
                    {
                        trace.style = PlotTraceStyle::LinesAndPoints;
                    }
                }
                RibbonAction::PlotSetColor(color) => {
                    let trace = ensure_plot_trace(plot, active_trace);
                    trace.color = color;
                }
                RibbonAction::PlotToggleLogX => {
                    if let Some(axis) = plot.primary_x_axis_mut() {
                        toggle_axis_log_scale(axis);
                    }
                }
                RibbonAction::PlotToggleLogY => {
                    if let Some(axis) = plot.primary_y_axis_mut() {
                        toggle_axis_log_scale(axis);
                    }
                }
                RibbonAction::PlotToggleBoxedCrossed => {
                    let currently_boxed = plot
                        .plot
                        .x_axes
                        .first()
                        .is_some_and(|axis| axis.axis_style == AxisStyle::Boxed)
                        && plot
                            .plot
                            .y_axes
                            .first()
                            .is_some_and(|axis| axis.axis_style == AxisStyle::Boxed);
                    let next = if currently_boxed {
                        AxisStyle::Crossed
                    } else {
                        AxisStyle::Boxed
                    };
                    for axis in plot
                        .plot
                        .x_axes
                        .iter_mut()
                        .chain(plot.plot.y_axes.iter_mut())
                    {
                        axis.axis_style = next;
                    }
                }
                RibbonAction::PlotToggleGridlines => {
                    let enabled = plot.plot.gridlines.x || plot.plot.gridlines.y;
                    plot.plot.gridlines.x = !enabled;
                    plot.plot.gridlines.y = !enabled;
                }
                RibbonAction::PlotAddVerticalMarker | RibbonAction::PlotAddHorizontalMarker => {
                    let vertical = matches!(action, RibbonAction::PlotAddVerticalMarker);
                    let value = if plot.plot.kind == PlotKind::Polar {
                        hover.as_ref().map_or(mid_y, |hover| hover.x_value)
                    } else if vertical {
                        hover.as_ref().map_or(mid_x, |hover| hover.x_value)
                    } else {
                        hover.as_ref().map_or(mid_y, |hover| hover.y_value)
                    };
                    let marker = if vertical {
                        MarkerSpec::vertical(value)
                    } else {
                        MarkerSpec::horizontal(value)
                    };
                    plot.plot.markers.push(marker);
                }
                RibbonAction::PlotClearMarkers => {
                    plot.plot.markers.clear();
                }
                RibbonAction::PlotToggleLegend => {
                    plot.plot.legend.visible = !plot.plot.legend.visible;
                }
                RibbonAction::PlotToggleAxisExpressions => {
                    plot.show_axis_expressions = !plot.show_axis_expressions;
                }
                RibbonAction::PlotToggleContourFill => {
                    if plot.plot.kind == PlotKind::Contour {
                        let spec = plot.plot.contour.get_or_insert_with(Default::default);
                        spec.filled = !spec.filled;
                    } else {
                        handled = false;
                    }
                }
                RibbonAction::PlotToggleContourLabels => {
                    if plot.plot.kind == PlotKind::Contour {
                        let spec = plot.plot.contour.get_or_insert_with(Default::default);
                        spec.show_labels = !spec.show_labels;
                    } else {
                        handled = false;
                    }
                }
                RibbonAction::PlotToggleContourColorbar => {
                    if plot.plot.kind == PlotKind::Contour {
                        let spec = plot.plot.contour.get_or_insert_with(Default::default);
                        spec.show_colorbar = !spec.show_colorbar;
                    } else {
                        handled = false;
                    }
                }
                RibbonAction::PlotToggle3DWireframe => {
                    if plot.plot.kind == PlotKind::Plot3D {
                        let spec = plot.plot.plot3d.get_or_insert_with(Default::default);
                        spec.wireframe = !spec.wireframe;
                    } else {
                        handled = false;
                    }
                }
                RibbonAction::PlotToggle3DSurfaceFill => {
                    if plot.plot.kind == PlotKind::Plot3D {
                        let spec = plot.plot.plot3d.get_or_insert_with(Default::default);
                        spec.surface_fill = !spec.surface_fill;
                    } else {
                        handled = false;
                    }
                }
                RibbonAction::PlotToggle3DColormap => {
                    if plot.plot.kind == PlotKind::Plot3D {
                        let spec = plot.plot.plot3d.get_or_insert_with(Default::default);
                        spec.use_colormap = !spec.use_colormap;
                    } else {
                        handled = false;
                    }
                }
                RibbonAction::PlotSet3DColormap(colormap) => {
                    if plot.plot.kind == PlotKind::Plot3D {
                        let spec = plot.plot.plot3d.get_or_insert_with(Default::default);
                        spec.colormap = colormap;
                        if colormap != PlotColorMap::None {
                            spec.use_colormap = true;
                        }
                    } else {
                        handled = false;
                    }
                }
                RibbonAction::PlotToggle3DProjection => {
                    if plot.plot.kind == PlotKind::Plot3D {
                        let spec = plot.plot.plot3d.get_or_insert_with(Default::default);
                        spec.projection = match spec.projection {
                            PlotProjection::Perspective => PlotProjection::Orthographic,
                            PlotProjection::Orthographic => PlotProjection::Perspective,
                        };
                    } else {
                        handled = false;
                    }
                }
                RibbonAction::PlotToggle3DColorbar => {
                    if plot.plot.kind == PlotKind::Plot3D {
                        let spec = plot.plot.plot3d.get_or_insert_with(Default::default);
                        spec.show_colorbar = !spec.show_colorbar;
                    } else {
                        handled = false;
                    }
                }
                _ => handled = false,
            }
        }
        if let Some(index) = new_active_trace {
            self.plot_active_trace = index;
        }
        if !handled {
            return false;
        }
        self.finish_structural("edit plot", before);
        if matches!(action, RibbonAction::PlotAddTrace)
            && let Some(index) = new_active_trace
        {
            let _ = self.begin_plot_field_edit(plot_id, PlotFieldId::TraceY(index));
        }
        true
    }

    /// Duplicate the selected region with a fresh id and select the copy.
    /// Select every top-level worksheet region (`Ctrl+A` on the canvas).
    pub fn select_all_regions(&mut self) -> bool {
        self.finish_editing();
        let ids: Vec<u64> = self
            .document
            .worksheet
            .regions()
            .iter()
            .map(|region| region.id)
            .collect();
        if ids.is_empty() {
            self.model.clear_selection();
            return false;
        }
        self.model.set_selection_many(ids);
        if let Some(id) = self.model.selected_region
            && let Some(page) = self
                .sheet
                .regions
                .iter()
                .find(|region| region.id == id)
                .map(|region| region.page)
                .or_else(|| self.sheet.document_region(id).map(|region| region.page))
        {
            self.current_page = page;
        }
        true
    }

    /// Copy the selected worksheet regions to the internal region clipboard
    /// and put a plain-text summary on the system clipboard.
    pub fn copy_selected_regions(&mut self, ctx: Option<&egui::Context>) -> bool {
        let ids = self.selected_ids();
        if ids.is_empty() {
            return false;
        }
        let mut live_ws = materialize_worksheet_for_save(&self.document.worksheet, &self.editor);
        let _ = crate::domain::materialize_solve_block_sources(&mut live_ws, &self.editor);
        let mut seen = BTreeSet::new();
        let mut items = Vec::new();
        for id in ids {
            let top = document_regions::top_level_region_id(&live_ws, id).unwrap_or(id);
            if !seen.insert(top) {
                continue;
            }
            let Some(region) = document_regions::find_region(&live_ws, top).cloned() else {
                continue;
            };
            let size = live_ws.region_size(top);
            let mut nested_ids = Vec::new();
            collect_nested_region_ids(&region.kind, &mut nested_ids);
            let nested_sizes = nested_ids
                .into_iter()
                .map(|nested| (nested, live_ws.region_size(nested)))
                .collect();
            items.push(ClippedRegion {
                region,
                size,
                nested_sizes,
            });
        }
        if items.is_empty() {
            return false;
        }
        let summary = items
            .iter()
            .map(|item| clipboard_region_summary(&item.region.kind))
            .collect::<Vec<_>>()
            .join("\n");
        self.region_clipboard = items;
        self.region_clipboard_summary = summary.clone();
        if let Some(ctx) = ctx {
            ctx.copy_text(summary);
        }
        true
    }

    /// Cut the selected worksheet regions as one undoable structural step.
    pub fn cut_selected_regions(&mut self, ctx: Option<&egui::Context>) -> bool {
        if self.selected_ids().is_empty() {
            return false;
        }
        self.finish_editing();
        self.flush_editor_journal();
        if !self.copy_selected_regions(ctx) {
            return false;
        }
        let before = self.capture_snapshot();
        let ids = self.selected_ids();
        let mut removed_any = false;
        for id in ids {
            if let Some(removed) =
                document_regions::remove_region_anywhere(&mut self.document.worksheet, id)
            {
                let mut removed_ids = vec![removed.id];
                collect_nested_region_ids(&removed.kind, &mut removed_ids);
                for removed_id in removed_ids {
                    self.editor.remove_region_source(removed_id);
                }
                removed_any = true;
            }
        }
        if !removed_any {
            return false;
        }
        self.model.clear_selection();
        self.current_page = self
            .current_page
            .min(self.document.worksheet.pages.len().saturating_sub(1));
        self.finish_structural("cut regions", before)
    }

    /// Paste the internal region clipboard near the cursor/insertion point
    /// with fresh non-colliding ids and one undoable structural transaction.
    pub fn paste_region_clipboard(&mut self) -> bool {
        if self.region_clipboard.is_empty() {
            return false;
        }
        let items = self.region_clipboard.clone();
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let page_count = self.document.worksheet.pages.len().max(1);
        let (target_page, anchor_local) = self.clipboard_paste_target();
        let target_page = target_page.min(page_count.saturating_sub(1));
        let min_x = items
            .iter()
            .map(|item| item.region.pos.x)
            .fold(f32::INFINITY, f32::min);
        let min_y = items
            .iter()
            .map(|item| item.region.pos.y)
            .fold(f32::INFINITY, f32::min);
        let anchor = mathcrab_document::Position {
            x: anchor_local.x + 12.0,
            y: anchor_local.y + 12.0,
        };
        let offset_x = anchor.x - min_x;
        let offset_y = anchor.y - min_y;
        let page_width = self
            .document
            .worksheet
            .pages
            .get(target_page)
            .map_or(612.0, |page| page.width);
        let page_height = self
            .document
            .worksheet
            .pages
            .get(target_page)
            .map_or(792.0, |page| page.height);
        let mut new_ids = Vec::new();
        for item in &items {
            let raw_pos = mathcrab_document::Position {
                x: item.region.pos.x + offset_x,
                y: item.region.pos.y + offset_y,
            };
            let width = item.size.map_or(72.0, |size| size.width.max(24.0));
            let height = item.size.map_or(24.0, |size| size.height.max(24.0));
            let pos = mathcrab_document::Position {
                x: raw_pos.x.clamp(0.0, (page_width - width).max(0.0)),
                y: raw_pos.y.clamp(0.0, (page_height - height).max(0.0)),
            };
            if let Some(new_id) =
                insert_clipped_region(&mut self.document.worksheet, item, target_page, pos)
            {
                self.editor
                    .ensure_region_from_worksheet(&self.document.worksheet, new_id);
                new_ids.push(new_id);
            }
        }
        if new_ids.is_empty() {
            return false;
        }
        self.model.set_selection_many(new_ids.iter().copied());
        self.current_page = target_page;
        self.insertion = None;
        self.finish_structural("paste regions", before)
    }

    fn clipboard_paste_target(&self) -> (usize, mathcrab_document::Position) {
        if let Some(point) = self.insertion_point() {
            return (point.page, point.pos);
        }
        if let Some((page, pos)) = self.last_pointer_doc_point {
            return (page, pos);
        }
        let page = self
            .current_page
            .min(self.document.worksheet.pages.len().saturating_sub(1));
        let margins = self.effective_margins();
        let count = self.document.worksheet.regions().len() as f32;
        (
            page,
            mathcrab_document::Position {
                x: margins.left.max(24.0) + (count % 5.0) * 16.0,
                y: margins.top.max(24.0) + (count % 10.0) * 22.0,
            },
        )
    }

    fn flush_pending_canvas_text(&mut self) {
        if self.any_dialog_open() || (self.find_open && self.find_field_focused) {
            self.pending_canvas_text.clear();
            return;
        }
        let text = std::mem::take(&mut self.pending_canvas_text);
        if text.is_empty() {
            return;
        }
        if self.active_math_editing() {
            self.apply_math_text(&text);
            return;
        }
        if self.active_rich_text_editing() {
            if self
                .editor
                .active_rich_text_editor()
                .is_some_and(|editor| editor.embedded_edit().is_some())
            {
                self.apply_rich_edit("edit embedded math", |editor| {
                    editor.insert_embedded_edit_text(&text)
                });
            } else {
                self.apply_rich_edit("type", |editor| editor.insert_text(&text));
            }
            return;
        }
        if self.editor.is_editing() {
            self.editor.insert_text(&text);
            return;
        }
        if self.insertion_point().is_some() {
            self.create_region_from_typing(&text);
            return;
        }
        if let Some(region_id) = self.model.selected_region {
            let editable = document_regions::find_region(&self.document.worksheet, region_id)
                .is_some_and(|region| {
                    matches!(
                        region.kind,
                        RegionKind::Math(_) | RegionKind::Text(_) | RegionKind::RichText(_)
                    )
                });
            if editable && self.start_editing_region(region_id) {
                if self.active_math_editing() {
                    self.apply_math_text(&text);
                } else if self.active_rich_text_editing() {
                    self.apply_rich_edit("type", |editor| editor.insert_text(&text));
                } else {
                    self.editor.insert_text(&text);
                }
            }
        }
    }

    pub fn duplicate_selected_region(&mut self) -> Option<u64> {
        let id = self.model.selected_region?;
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let live_rich = self.editor.region_rich_text_document(id).cloned();
        let new_id = duplicate_region(&mut self.document.worksheet, id)?;
        if let Some(mut document) = live_rich {
            let mut next_id = self.next_region_or_embedded_id();
            let first_id = next_id;
            for paragraph in &mut document.paragraphs {
                for inline in &mut paragraph.inlines {
                    if let InlineNode::EmbeddedMath { id, .. } = inline {
                        *id = next_id;
                        next_id = next_id.saturating_add(1);
                    }
                }
            }
            if next_id > first_id {
                self.document
                    .worksheet
                    .reserve_id_through(next_id.saturating_sub(1));
            }
            self.document
                .worksheet
                .replace_region_kind(new_id, RegionKind::RichText(document.clone()));
            self.editor.register_rich_text_region(new_id, &document);
        } else if !self.editor.duplicate_region_source(id, new_id) {
            self.editor
                .ensure_region_from_worksheet(&self.document.worksheet, new_id);
        }
        self.model.set_selection(Some(new_id));
        if let Some(page) = self.document.worksheet.region_page(new_id) {
            self.current_page = page;
        }
        self.finish_structural("duplicate region", before);
        Some(new_id)
    }

    /// Delete the selected region and record one structural undo transaction.
    pub fn delete_selected_region(&mut self) -> bool {
        let Some(id) = self.model.selected_region else {
            return false;
        };
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        if document_regions::remove_region_anywhere(&mut self.document.worksheet, id).is_none() {
            return false;
        }
        self.editor.remove_region_source(id);
        self.model.clear_selection();
        self.current_page = self
            .current_page
            .min(self.document.worksheet.pages.len().saturating_sub(1));
        self.finish_structural("delete region", before)
    }

    fn selected_region_bounds(&self, id: u64) -> crate::domain::Size {
        self.sheet.bounds_for_id(id).unwrap_or_default()
    }

    /// Move the selected region by a delta in points with page-boundary
    /// handling; records one structural undo transaction.
    pub fn move_selected_by(&mut self, dx: f32, dy: f32) -> bool {
        let Some(id) = self.model.selected_region else {
            return false;
        };
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let bounds = self.selected_region_bounds(id);
        if !move_region_by_paged(&mut self.document.worksheet, id, dx, dy, bounds) {
            return false;
        }
        if let Some(page) = self.document.worksheet.region_page(id) {
            self.current_page = page;
        }
        self.finish_structural("move region", before)
    }

    /// Resize the selected region by a delta in points through its explicit
    /// size; records one structural undo transaction.
    pub fn resize_selected_by(&mut self, dw: f32, dh: f32) -> bool {
        let Some(id) = self.model.selected_region else {
            return false;
        };
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let bounds = self.selected_region_bounds(id);
        if !crate::worksheet_authoring::resize_region_by(
            &mut self.document.worksheet,
            id,
            bounds,
            dw,
            dh,
        ) {
            return false;
        }
        self.finish_structural("resize region", before)
    }

    /// Add a page after the current one matching the current page geometry
    /// (falling back to the page setup when there is no current page), make it
    /// current and record history.
    pub fn add_page_current(&mut self) -> Option<usize> {
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let page = self
            .document
            .worksheet
            .pages
            .get(self.current_page)
            .copied()
            .unwrap_or_else(|| self.preferences.page_setup.page());
        let index = add_page_with_geometry(&mut self.document.worksheet, page)?;
        self.current_page = index;
        self.finish_structural("add page", before);
        self.scroll_to_current_page();
        Some(index)
    }

    /// Remove the current page (keeping at least one page) and clamp current.
    pub fn remove_current_page(&mut self) -> bool {
        if self.document.worksheet.pages.len() <= 1 {
            self.status_error = Some("Cannot remove the only page".to_string());
            return false;
        }
        self.finish_editing();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        let page = self
            .current_page
            .min(self.document.worksheet.pages.len() - 1);
        if !remove_page(&mut self.document.worksheet, page) {
            return false;
        }
        self.current_page = page.min(self.document.worksheet.pages.len().saturating_sub(1));
        if let Some(selected) = self.model.selected_region
            && let Some(region_page) = self.document.worksheet.region_page(selected)
        {
            self.current_page = region_page.min(self.document.worksheet.pages.len() - 1);
        }
        self.status_error = None;
        self.finish_structural("remove page", before)
    }

    fn scroll_to_current_page(&mut self) {
        let layouts = crate::domain::page_layouts_for_mode(
            &self.document.worksheet.pages,
            self.document.worksheet.page_presentation.view_mode,
        );
        let Some(layout) = layouts.get(self.current_page) else {
            return;
        };
        let zoom = self.model.view.zoom();
        self.model.view.set_pan(Point {
            x: self.model.view.pan().x,
            y: DEFAULT_PAN.y - layout.origin.y * zoom,
        });
    }

    /// Switch the active page (clamped) and scroll it into view.
    pub fn go_to_page(&mut self, page: usize) {
        if page < self.document.worksheet.pages.len() && page != self.current_page {
            self.current_page = page;
            self.scroll_to_current_page();
        }
    }

    /// Move to the next page when one exists.
    pub fn next_page(&mut self) -> bool {
        if self.current_page + 1 < self.document.worksheet.pages.len() {
            self.go_to_page(self.current_page + 1);
            true
        } else {
            false
        }
    }

    /// Move to the previous page when one exists.
    pub fn prev_page(&mut self) -> bool {
        if self.current_page > 0 {
            self.go_to_page(self.current_page - 1);
            true
        } else {
            false
        }
    }

    /// Render one frame of the application.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if !self.fonts_installed {
            install_ui_font(&ctx);
            self.fonts_installed = true;
        }
        self.apply_theme(&ctx);
        self.apply_display_preferences(&ctx);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
            .unwrap_or(0);
        self.editor.set_now_ms(now_ms);
        self.process_global_events(&ctx);
        self.process_editor_events(&ctx);
        self.sync_sheet_if_needed();

        // Top document tab strip: multiple open worksheets with dirty markers,
        // close buttons and a new-tab (+) button.
        let active_tab_index = self.workspace.active_index();
        let tab_rows: Vec<(usize, String, String, bool, bool)> = self
            .workspace
            .tabs()
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let (title, dirty) = if index == active_tab_index {
                    (
                        self.document.display_name(),
                        self.document.dirty || self.editor.dirty(),
                    )
                } else {
                    (tab.title(), tab.is_dirty())
                };
                let label = if dirty {
                    format!("{title} *")
                } else {
                    title.clone()
                };
                (index, title, label, index == active_tab_index, dirty)
            })
            .collect();
        let mut tab_click: Option<usize> = None;
        let mut tab_close: Option<usize> = None;
        let mut tab_new = false;
        egui::Panel::top("mathcrab_doc_tabs").show(ui, |ui| {
            let palette = Palette::for_theme(ui.visuals().dark_mode);
            ui.horizontal(|ui| {
                for (index, title, label, active, _dirty) in &tab_rows {
                    let text = if *active {
                        egui::RichText::new(label)
                            .strong()
                            .color(palette.accent_text)
                    } else {
                        egui::RichText::new(label)
                    };
                    if ui
                        .selectable_label(*active, text)
                        .on_hover_text(format!("Switch to {title}"))
                        .clicked()
                    {
                        tab_click = Some(*index);
                    }
                    if ui
                        .small_button("×")
                        .on_hover_text(format!("Close {title} (Ctrl+W)"))
                        .clicked()
                    {
                        tab_close = Some(*index);
                    }
                    ui.add_space(4.0);
                }
                if ui
                    .button("+")
                    .on_hover_text("New document tab (Ctrl+T)")
                    .clicked()
                {
                    tab_new = true;
                }
            });
        });
        if let Some(index) = tab_click {
            self.switch_to_tab(index);
        }
        if tab_new {
            self.new_tab();
        }
        if let Some(index) = tab_close {
            self.request_close_tab(index);
        }
        self.sync_sheet_if_needed();
        let errors = self.error_region_ids();
        self.error_trace.refresh(errors);
        let error_count = self.error_trace.len();

        let mut ribbon_actions: Vec<RibbonAction> = Vec::new();
        let mut text_actions: Vec<TextFormatAction> = Vec::new();
        let mut open_hyperlink = false;
        let mut insert_inline_math = false;
        let mut open_recent: Option<PathBuf> = None;
        let mut recovery_restore = false;
        let mut recovery_discard = false;
        let mut dismiss_error = false;
        let mut dismiss_notice = false;

        let page_setup_summary = self.preferences.page_setup.summary();
        let theme_label = format!("Theme: {}", self.preferences.theme);
        let zoom_percent = (self.model.view.zoom() * 100.0).round() as i32;
        let editing = self.editor.is_editing();
        let can_undo = self.history.can_undo();
        let can_redo = self.history.can_redo();
        let selected = self.model.selected_region;
        let page_count = self.document.worksheet.pages.len();
        let current_page = self.current_page;
        let placement = self.placement;
        let show_grid = self.preferences.show_grid;
        let active_tab = self.ribbon_state.active_tab;
        let active_plot = self.active_plot_info();
        let plot_crosshair = self.plot_crosshair;
        let current_text_format: Option<CurrentTextFormat> = if self.active_rich_text_editing() {
            self.editor
                .active_rich_text_editor()
                .map(RichTextEditor::current_format)
        } else {
            None
        };
        let format_target = self.formatting_target_region();
        let active_result_format = effective_result_format(&self.document.worksheet, format_target);
        let target_has_override = format_target
            .and_then(|id| self.document.worksheet.region(id))
            .and_then(|region| region.result_format.as_ref())
            .is_some_and(|override_format| !override_format.is_empty());
        let custom_format_active = match format_target {
            Some(id) => region_has_custom_format(&self.document.worksheet, id),
            None => self.document.worksheet.result_format != ResultFormat::default(),
        };
        let active_label = self.active_label;
        let picker_rows = self.matrix_picker_rows;
        let picker_cols = self.matrix_picker_cols;
        let page_presentation = self.document.worksheet.page_presentation;
        let calculation = self.document.worksheet.calculation;
        let unit_system = UnitSystemSetting::from_worksheet(&self.document.worksheet);
        let selected_disabled = self.selected_region_disabled();
        let selected_show_border = selected
            .and_then(|id| document_regions::find_region(&self.document.worksheet, id))
            .is_some_and(|region| region.show_border);
        let selected_area_id = self.selected_area_id();
        let selected_area_collapsed = selected_area_id
            .and_then(|id| self.document.worksheet.region(id))
            .is_some_and(|region| matches!(&region.kind, RegionKind::Area(area) if area.collapsed));
        let selected_area_locked = selected_area_id
            .and_then(|id| self.document.worksheet.region(id))
            .is_some_and(|region| matches!(&region.kind, RegionKind::Area(area) if area.locked));
        let selected_count = self.selected_ids().len();
        let recent_files: Vec<PathBuf> = self
            .preferences
            .recent_files
            .iter()
            .take(MAX_RECENT_DISPLAYED)
            .cloned()
            .collect();
        let recovery_first = self.recovery_pending.first().cloned();
        let recovery_count = self.recovery_pending.len();
        let icon_color = ui.visuals().text_color();
        let icon_textures: HashMap<Icon, egui::load::SizedTexture> = Icon::ALL
            .iter()
            .map(|&icon| (icon, self.art.icon(&ctx, icon, icon_color)))
            .collect();
        let img = |icon: Icon| egui::Image::from_texture(icon_textures[&icon]);
        let icon_button =
            |icon: Icon, text: &str| egui::Button::image_and_text(img(icon), text.to_owned());

        egui::Panel::top("mathcrab_toolbar").show(ui, |ui| {
            let ribbon_palette = Palette::for_theme(ui.visuals().dark_mode);
            // Row 1: File menu + Undo/Redo quick access + Ribbon tabs + right-aligned Calculate & Shortcuts.
            // Narrow windows shorten the quick actions so that they never cover
            // the last Ribbon tab.
            let compact = ui.available_width() < RIBBON_FULL_LABELS_MIN_WIDTH;
            ui.horizontal(|ui| {
                ui.menu_button("File", |ui| {
                    if ui
                        .add(icon_button(Icon::FileNew, "New"))
                        .on_hover_text(
                            "Create a blank worksheet using the current page setup (Ctrl/Cmd+N)",
                        )
                        .clicked()
                    {
                        ribbon_actions.push(RibbonAction::New);
                        ui.close();
                    }
                    if ui
                        .add(icon_button(Icon::FileOpen, "Open…"))
                        .on_hover_text(
                            "Open a .mcrab or .mcdx worksheet (Ctrl/Cmd+O); files can also be dropped on the window",
                        )
                        .clicked()
                    {
                        ribbon_actions.push(RibbonAction::Open);
                        ui.close();
                    }
                    if ui
                        .add(icon_button(Icon::Save, "Save"))
                        .on_hover_text("Save the worksheet (Ctrl/Cmd+S)")
                        .clicked()
                    {
                        ribbon_actions.push(RibbonAction::Save);
                        ui.close();
                    }
                    if ui
                        .add(icon_button(Icon::SaveAs, "Save As…"))
                        .on_hover_text("Save to a new .mcrab path (Shift+Ctrl/Cmd+S)")
                        .clicked()
                    {
                        ribbon_actions.push(RibbonAction::SaveAs);
                        ui.close();
                    }
                    ui.separator();
                    let recent_label = format!("Recent ({})", recent_files.len());
                    ui.menu_image_text_button(img(Icon::History), recent_label, |ui| {
                        if recent_files.is_empty() {
                            ui.label("No recent files");
                        }
                        for path in &recent_files {
                            let label = path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.to_string_lossy().into_owned());
                            if ui
                                .button(label)
                                .on_hover_text(path.display().to_string())
                                .clicked()
                            {
                                open_recent = Some(path.clone());
                                ui.close();
                            }
                        }
                    });
                    ui.separator();
                    if ui
                        .add(icon_button(Icon::ExportPdf, "Export PDF…"))
                        .on_hover_text(
                            "Export all pages to vector PDF using page setup (Ctrl+Alt+E)",
                        )
                        .clicked()
                    {
                        ribbon_actions.push(RibbonAction::ExportPdfAll);
                        ui.close();
                    }
                    if ui
                        .add(icon_button(Icon::ExportPdf, "Export current page…"))
                        .on_hover_text("Export only the active page to vector PDF")
                        .clicked()
                    {
                        ribbon_actions.push(RibbonAction::ExportPdfCurrent);
                        ui.close();
                    }
                    if ui
                        .add(icon_button(Icon::ExportPdf, "Export HTML…"))
                        .on_hover_text("Export all pages to a self-contained HTML document")
                        .clicked()
                    {
                        ribbon_actions.push(RibbonAction::ExportHtml);
                        ui.close();
                    }
                    if ui
                        .add(icon_button(Icon::ExportPdf, "Export RTF…"))
                        .on_hover_text("Export the worksheet to a Rich Text Format document")
                        .clicked()
                    {
                        ribbon_actions.push(RibbonAction::ExportRtf);
                        ui.close();
                    }
                    if ui
                        .add(icon_button(Icon::Print, "Print…"))
                        .on_hover_text(
                            "Generate a temporary PDF and print it or open it in the system viewer",
                        )
                        .clicked()
                    {
                        ribbon_actions.push(RibbonAction::PrintPdf);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("About Mathcrab…").clicked() {
                        ribbon_actions.push(RibbonAction::OpenAbout);
                        ui.close();
                    }
                });
                ui.separator();
                let undo_label = if compact { "" } else { "Undo" };
                let undo = ui.add_enabled(can_undo, icon_button(Icon::Undo, undo_label));
                if name_button(undo, "Undo")
                    .on_hover_text("Undo the latest edit (Ctrl/Cmd+Z)")
                    .clicked()
                {
                    ribbon_actions.push(RibbonAction::Undo);
                }
                let redo_label = if compact { "" } else { "Redo" };
                let redo = ui.add_enabled(can_redo, icon_button(Icon::Redo, redo_label));
                if name_button(redo, "Redo")
                    .on_hover_text("Redo the latest undone edit (Shift+Ctrl/Cmd+Z or Ctrl+Y)")
                    .clicked()
                {
                    ribbon_actions.push(RibbonAction::Redo);
                }
                ui.separator();
                ui.scope(|ui| {
                    // Compact tab spacing so all nine Prime 12 Ribbon tabs
                    // coexist with File/Undo/Redo and F5/Shortcuts at 1280px.
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.spacing_mut().button_padding = Vec2::new(4.0, 2.0);
                    for &tab in RibbonTab::ALL {
                        let is_active = active_tab == tab;
                        let text = if is_active {
                            egui::RichText::new(tab.label())
                                .strong()
                                .color(ribbon_palette.accent_text)
                        } else {
                            egui::RichText::new(tab.label())
                        };
                        let tab_resp = ui.selectable_label(is_active, text);
                        if is_active {
                            let rect = tab_resp.rect;
                            ui.painter().hline(
                                rect.x_range(),
                                rect.max.y,
                                Stroke::new(2.0, ribbon_palette.accent_text),
                            );
                        }
                        if tab_resp.clicked() {
                            self.ribbon_state.select_tab(tab);
                        }
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if compact { "F1" } else { "? Shortcuts (F1)" };
                    let shortcuts = ui.add(icon_button(Icon::Keyboard, label));
                    if name_button(shortcuts, "? Shortcuts (F1)")
                        .on_hover_text("Show all keyboard shortcuts (F1)")
                        .clicked()
                    {
                        ribbon_actions.push(RibbonAction::OpenShortcutsHelp);
                    }
                    let calculate = ui.button(if compact { "F5" } else { "F5 Calculate" });
                    if name_button(calculate, "F5 Calculate")
                        .on_hover_text("Recalculate the entire worksheet now (F5)")
                        .clicked()
                    {
                        ribbon_actions.push(RibbonAction::RecalculateNow);
                    }
                });
            });

            // Brand hairline under the tab row; the active tab's bolder
            // underline sits just above it.
            let (rule, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), 6.0),
                egui::Sense::hover(),
            );
            ui.painter().hline(
                rule.x_range(),
                rule.center().y,
                Stroke::new(1.0, ribbon_palette.accent_line),
            );

            // Row 2: Fixed-height grouped Ribbon band shared by all nine tabs.
            ribbon_body(ui, |ui| match active_tab {
                RibbonTab::TextFormatting => {
                    show_text_formatting_ribbon(
                        ui,
                        current_text_format.as_ref(),
                        &mut text_actions,
                        &mut ribbon_actions,
                        &mut open_hyperlink,
                        &mut insert_inline_math,
                    );
                }
                RibbonTab::Math => {
                    ribbon_group(ui, "Regions", |ui| {
                        ribbon_row(ui, |ui| {
                            let math_selected = placement == Some(RegionTool::Math);
                            if ui
                                .add_enabled(
                                    !editing,
                                    egui::Button::selectable(
                                        math_selected,
                                        (img(Icon::MathRegion), "Math region"),
                                    ),
                                )
                                .on_hover_text(
                                    "Click a page to place a math region · Ctrl/Cmd+Shift+M",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::InsertMath);
                            }
                            let text_selected = placement == Some(RegionTool::RichText);
                            if ui
                                .add_enabled(
                                    !editing,
                                    egui::Button::selectable(
                                        text_selected,
                                        (img(Icon::TextRegion), "Text box"),
                                    ),
                                )
                                .on_hover_text(
                                    "Insert a rich text box with formatting and inline math",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::InsertTextBox);
                            }
                            if ui
                                .add_enabled(
                                    !editing,
                                    icon_button(Icon::TextRegion, "Text block"),
                                )
                                .on_hover_text(
                                    "Insert a full-width text block (Ctrl/Cmd+Shift+T)",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::InsertTextBlock);
                            }
                        });
                        ribbon_row(ui, |ui| {
                            if ui
                                .add_enabled(
                                    selected.is_some() && !editing,
                                    icon_button(Icon::Duplicate, "Duplicate"),
                                )
                                .on_hover_text("Duplicate selected region (Ctrl/Cmd+D)")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::DuplicateRegion);
                            }
                            if ui
                                .add_enabled(
                                    selected.is_some() && !editing,
                                    icon_button(Icon::Delete, "Delete"),
                                )
                                .on_hover_text("Delete selected region (Delete or Backspace)")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::DeleteRegion);
                            }
                        });
                    });
                    ribbon_group(ui, "Operators & Symbols", |ui| {
                        ribbon_row(ui, |ui| {
                            ui.menu_button("Operators", |ui| {
                                ui.label(egui::RichText::new("Math Operators").strong());
                                ui.separator();
                                egui::Grid::new("ribbon_operators_grid")
                                    .num_columns(4)
                                    .spacing([6.0, 6.0])
                                    .show(ui, |ui| {
                                        for (idx, item) in OPERATOR_PALETTE.iter().enumerate() {
                                            let btn = egui::Button::new(format!(
                                                "{}  {}",
                                                item.glyph, item.label
                                            ))
                                            .min_size(Vec2::new(108.0, 24.0));
                                            if ui
                                                .add(btn)
                                                .on_hover_text(format!(
                                                    "{} (shortcut: {})",
                                                    item.label, item.shortcut
                                                ))
                                                .clicked()
                                            {
                                                ribbon_actions
                                                    .push(RibbonAction::InsertOperator(item.kind));
                                                ui.close();
                                            }
                                            if (idx + 1) % 4 == 0 {
                                                ui.end_row();
                                            }
                                        }
                                    });
                            });
                            ui.menu_button("Symbols (α β π)", |ui| {
                                ui.label(
                                    egui::RichText::new(
                                        "Greek Letters (type Latin + Ctrl+G)",
                                    )
                                    .strong(),
                                );
                                ui.separator();
                                egui::Grid::new("ribbon_greek_grid")
                                    .num_columns(8)
                                    .spacing([4.0, 4.0])
                                    .show(ui, |ui| {
                                        for (idx, item) in GREEK_PALETTE.iter().enumerate() {
                                            let btn = egui::Button::new(item.glyph.to_string())
                                                .min_size(Vec2::new(28.0, 24.0));
                                            if ui
                                                .add(btn)
                                                .on_hover_text(format!(
                                                    "{} — type '{}' then Ctrl+G",
                                                    item.name, item.latin_key
                                                ))
                                                .clicked()
                                            {
                                                ribbon_actions
                                                    .push(RibbonAction::InsertGreek(item.glyph));
                                                ui.close();
                                            }
                                            if (idx + 1) % 8 == 0 {
                                                ui.end_row();
                                            }
                                        }
                                    });
                            });
                            ui.menu_button("Calculus", |ui| {
                                ui.label(egui::RichText::new("Calculus").strong());
                                if ui.button("∫  Integral (Ctrl+Shift+I)").clicked() {
                                    ribbon_actions.push(RibbonAction::InsertIntegral);
                                    ui.close();
                                }
                                if ui.button("d/dx  Derivative (Ctrl+Shift+D)").clicked() {
                                    ribbon_actions.push(RibbonAction::InsertDerivative {
                                        partial: false,
                                    });
                                    ui.close();
                                }
                                if ui.button("∂/∂x  Partial Derivative").clicked() {
                                    ribbon_actions.push(RibbonAction::InsertDerivative {
                                        partial: true,
                                    });
                                    ui.close();
                                }
                                if ui.button("∑  Summation (Ctrl+Shift+4)").clicked() {
                                    ribbon_actions.push(RibbonAction::InsertSummation);
                                    ui.close();
                                }
                                if ui.button("∏  Product (Ctrl+Shift+3)").clicked() {
                                    ribbon_actions.push(RibbonAction::InsertProduct);
                                    ui.close();
                                }
                                if ui.button("lim  Limit").clicked() {
                                    ribbon_actions.push(RibbonAction::InsertLimit);
                                    ui.close();
                                }
                                if ui.button("∇  Gradient (Ctrl+Shift+G)").clicked() {
                                    ribbon_actions.push(RibbonAction::InsertGradient);
                                    ui.close();
                                }
                                ui.separator();
                                ui.label(egui::RichText::new("Symbolic Evaluation").strong());
                                if ui.button("→  Symbolic Evaluation (Ctrl+.)").clicked() {
                                    ribbon_actions.push(RibbonAction::InsertSymbolicEval);
                                    ui.close();
                                }
                                if ui.button("Hide LHS").clicked() {
                                    ribbon_actions.push(RibbonAction::ToggleHideSymbolicLhs);
                                    ui.close();
                                }
                                if ui.button("Hide Keywords").clicked() {
                                    ribbon_actions.push(RibbonAction::ToggleHideSymbolicKeywords);
                                    ui.close();
                                }
                                ui.separator();
                                ui.label(egui::RichText::new("Extended Operators").strong());
                                egui::Grid::new("ribbon_extended_ops_grid")
                                    .num_columns(3)
                                    .spacing([6.0, 4.0])
                                    .show(ui, |ui| {
                                        for (label, action) in [
                                            (
                                                "n!",
                                                RibbonAction::InsertPostfix(PostfixKind::Factorial),
                                            ),
                                            (
                                                "%",
                                                RibbonAction::InsertPostfix(PostfixKind::Percent),
                                            ),
                                            (
                                                "Mᵀ (Ctrl+Shift+T)",
                                                RibbonAction::InsertPostfix(
                                                    PostfixKind::Transpose,
                                                ),
                                            ),
                                            (
                                                "M⁻¹",
                                                RibbonAction::InsertPostfix(PostfixKind::Inverse),
                                            ),
                                            (
                                                "x̄ Conjugate",
                                                RibbonAction::InsertPostfix(
                                                    PostfixKind::Conjugate,
                                                ),
                                            ),
                                            (
                                                "→v Vectorize (Ctrl+Shift+^)",
                                                RibbonAction::InsertPostfix(
                                                    PostfixKind::Vectorize,
                                                ),
                                            ),
                                            (
                                                "u × v Cross (Ctrl+8)",
                                                RibbonAction::InsertInfix(InfixKind::Cross),
                                            ),
                                            (
                                                "|M| Determinant",
                                                RibbonAction::InsertPostfix(
                                                    PostfixKind::Determinant,
                                                ),
                                            ),
                                            (
                                                "∑v Vector Sum",
                                                RibbonAction::InsertPostfix(
                                                    PostfixKind::VectorSum,
                                                ),
                                            ),
                                            (
                                                "M⟨r⟩ Row (Ctrl+Shift+R)",
                                                RibbonAction::InsertInfix(InfixKind::MatrixRow),
                                            ),
                                            (
                                                "M⟨c⟩ Column (Ctrl+Shift+C)",
                                                RibbonAction::InsertInfix(
                                                    InfixKind::MatrixColumn,
                                                ),
                                            ),
                                            (
                                                "≡ Global Define (Ctrl+Shift+~)",
                                                RibbonAction::InsertGlobalDefine,
                                            ),
                                            (
                                                "= Bold Equality (Ctrl+=)",
                                                RibbonAction::InsertBoldEqual,
                                            ),
                                            (
                                                "↵ Equation Break (Ctrl+Shift+Enter)",
                                                RibbonAction::ToggleEquationBreak,
                                            ),
                                        ] {
                                            if ui.button(label).clicked() {
                                                ribbon_actions.push(action);
                                                ui.close();
                                            }
                                        }
                                    });
                            });
                            ui.menu_button("Programming", |ui| {
                                ui.label(egui::RichText::new("Programming").strong());
                                ui.separator();
                                for (label, shortcut, statement) in [
                                    ("Program block", "]", None),
                                    ("Local assignment ←", "{", Some(ProgramStatementKind::LocalAssign)),
                                    ("if", "}", Some(ProgramStatementKind::If)),
                                    ("else if", "Ctrl+;", Some(ProgramStatementKind::ElseIf)),
                                    ("also if", "Ctrl+Shift+)", Some(ProgramStatementKind::AlsoIf)),
                                    ("else", "Ctrl+Shift+}", Some(ProgramStatementKind::Else)),
                                    ("for", "Ctrl+Shift+\"", Some(ProgramStatementKind::For)),
                                    ("while", "Ctrl+]", Some(ProgramStatementKind::While)),
                                    ("return", "Ctrl+\\", Some(ProgramStatementKind::Return)),
                                    ("break", "Ctrl+Shift+{", Some(ProgramStatementKind::Break)),
                                    ("continue", "Ctrl+Shift+:", Some(ProgramStatementKind::Continue)),
                                    ("try / on error", "Ctrl+[", Some(ProgramStatementKind::Try)),
                                ] {
                                    let button = egui::Button::new(label).shortcut_text(shortcut);
                                    if ui.add(button).accessible_name(label).clicked() {
                                        ribbon_actions.push(statement.map_or(
                                            RibbonAction::InsertProgram,
                                            RibbonAction::InsertProgramStatement,
                                        ));
                                        ui.close();
                                    }
                                }
                            });
                        });
                        ribbon_row(ui, |ui| {
                            ui.menu_button("Symbolics", |ui| {
                                ui.label(
                                    egui::RichText::new("Symbolic Keywords & Modifiers").strong(),
                                );
                                ui.separator();
                                if ui.button("→ Insert Symbolic Evaluation (Ctrl+.)").clicked() {
                                    ribbon_actions.push(RibbonAction::InsertSymbolicEval);
                                    ui.close();
                                }
                                if ui.button("Remove Last Keyword").clicked() {
                                    ribbon_actions.push(RibbonAction::RemoveSymbolicKeyword);
                                    ui.close();
                                }
                                if ui.button("Hide LHS").clicked() {
                                    ribbon_actions.push(RibbonAction::ToggleHideSymbolicLhs);
                                    ui.close();
                                }
                                if ui.button("Hide Keywords").clicked() {
                                    ribbon_actions.push(RibbonAction::ToggleHideSymbolicKeywords);
                                    ui.close();
                                }
                                ui.separator();
                                ui.label(egui::RichText::new("Keywords").small().strong());
                                egui::Grid::new("ribbon_symbolic_keywords_grid")
                                    .num_columns(3)
                                    .spacing([4.0, 3.0])
                                    .show(ui, |ui| {
                                        for (idx, item) in SYMBOLIC_KEYWORDS.iter().enumerate() {
                                            if ui
                                                .button(item.name)
                                                .on_hover_text(item.description)
                                                .clicked()
                                            {
                                                ribbon_actions.push(
                                                    RibbonAction::AddSymbolicKeyword(item.name),
                                                );
                                                ui.close();
                                            }
                                            if (idx + 1) % 3 == 0 {
                                                ui.end_row();
                                            }
                                        }
                                    });
                                ui.separator();
                                ui.label(egui::RichText::new("Modifiers").small().strong());
                                ui.horizontal_wrapped(|ui| {
                                    for item in SYMBOLIC_MODIFIERS {
                                        if ui
                                            .button(item.name)
                                            .on_hover_text(item.description)
                                            .clicked()
                                        {
                                            ribbon_actions.push(
                                                RibbonAction::AddSymbolicKeyword(item.name),
                                            );
                                            ui.close();
                                        }
                                    }
                                });
                            });
                            ui.menu_button("Constants", |ui| {
                                ui.label(egui::RichText::new("Math Constants").strong());
                                ui.separator();
                                egui::Grid::new("ribbon_constants_grid")
                                    .num_columns(2)
                                    .spacing([6.0, 4.0])
                                    .show(ui, |ui| {
                                        for (idx, item) in CONSTANTS_PALETTE.iter().enumerate() {
                                            if ui
                                                .button(format!("{}  {}", item.symbol, item.label))
                                                .clicked()
                                            {
                                                ribbon_actions.push(RibbonAction::InsertConstant(
                                                    item.symbol,
                                                ));
                                                ui.close();
                                            }
                                            if (idx + 1) % 2 == 0 {
                                                ui.end_row();
                                            }
                                        }
                                    });
                            });
                            ui.menu_button("Labels", |ui| {
                                ui.label(egui::RichText::new("Identifier Labels").strong());
                                ui.separator();
                                for &label in IdentifierLabel::ALL {
                                    if ui
                                        .selectable_label(
                                            active_label == label,
                                            label.label(),
                                        )
                                        .on_hover_text(format!(
                                            "Assign '{}' label style to the active token",
                                            label.label()
                                        ))
                                        .clicked()
                                    {
                                        ribbon_actions.push(RibbonAction::SetLabel(label));
                                        ui.close();
                                    }
                                }
                            });
                            ui.menu_button("Units", |ui| {
                                ui.label(egui::RichText::new("Unit System").strong());
                                ui.horizontal_wrapped(|ui| {
                                    for &kind in UnitSystemSetting::ALL {
                                        if ui
                                            .selectable_label(
                                                unit_system == kind,
                                                kind.label(),
                                            )
                                            .clicked()
                                        {
                                            ribbon_actions.push(RibbonAction::SetUnitSystem(kind));
                                            ui.close();
                                        }
                                    }
                                });
                                ui.separator();
                                ui.label(egui::RichText::new("Engineering Units").strong());
                                ui.separator();
                                egui::ScrollArea::vertical()
                                    .max_height(320.0)
                                    .show(ui, |ui| {
                                        for &category in UnitCategory::ALL {
                                            ui.label(
                                                egui::RichText::new(category.label())
                                                    .small()
                                                    .strong(),
                                            );
                                            ui.horizontal_wrapped(|ui| {
                                                for item in UNIT_PALETTE
                                                    .iter()
                                                    .filter(|u| u.category == category)
                                                {
                                                    if ui
                                                        .button(item.symbol)
                                                        .on_hover_text(format!(
                                                            "{} ({})",
                                                            item.label, item.symbol
                                                        ))
                                                        .clicked()
                                                    {
                                                        ribbon_actions.push(
                                                            RibbonAction::InsertUnit(item.symbol),
                                                        );
                                                        ui.close();
                                                    }
                                                }
                                            });
                                            ui.add_space(2.0);
                                        }
                                    });
                            });
                        });
                    });
                }
                RibbonTab::MatricesTables => {
                    ribbon_group(ui, "Matrix Size", |ui| {
                        ribbon_row(ui, |ui| {
                            ui.menu_button("Insert Matrix ▾", |ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Insert Matrix ({}×{})",
                                        picker_rows, picker_cols
                                    ))
                                    .strong(),
                                );
                                ui.separator();
                                egui::Grid::new("ribbon_matrix_size_picker")
                                    .spacing([1.0, 1.0])
                                    .show(ui, |ui| {
                                        for r in 1..=6usize {
                                            for c in 1..=8usize {
                                                let selected = r <= picker_rows && c <= picker_cols;
                                                let text = if selected { "■" } else { "□" };
                                                let btn = egui::Button::new(text)
                                                    .min_size(Vec2::splat(13.0));
                                                if ui
                                                    .add(btn)
                                                    .on_hover_text(format!(
                                                        "Insert {r}×{c} matrix"
                                                    ))
                                                    .clicked()
                                                {
                                                    ribbon_actions.push(
                                                        RibbonAction::MatrixSetSize {
                                                            rows: r,
                                                            cols: c,
                                                        },
                                                    );
                                                    ui.close();
                                                }
                                            }
                                            ui.end_row();
                                        }
                                    });
                            });
                            ui.label(
                                egui::RichText::new(format!("{}×{}", picker_rows, picker_cols))
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                            );
                        });
                        ribbon_row(ui, |ui| {
                            ui.label(
                                egui::RichText::new("Pick rows × columns")
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                            );
                        });
                    });
                    ribbon_group(ui, "Rows & Columns", |ui| {
                        ribbon_row(ui, |ui| {
                            if ui
                                .button("Insert Above")
                                .on_hover_text("Insert a row above the active matrix cell")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::MatrixInsertRowAbove);
                            }
                            if ui
                                .button("Insert Below")
                                .on_hover_text("Insert a row below the active matrix cell")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::MatrixInsertRowBelow);
                            }
                            if ui
                                .button("Insert Left")
                                .on_hover_text("Insert a column left of the active matrix cell")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::MatrixInsertColLeft);
                            }
                        });
                        ribbon_row(ui, |ui| {
                            if ui
                                .button("Insert Right")
                                .on_hover_text("Insert a column right of the active matrix cell")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::MatrixInsertColRight);
                            }
                            if ui
                                .button("Delete Row")
                                .on_hover_text("Delete the active matrix row")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::MatrixDeleteRow);
                            }
                            if ui
                                .button("Delete Column")
                                .on_hover_text("Delete the active matrix column")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::MatrixDeleteCol);
                            }
                        });
                    });
                    ribbon_group(ui, "Operators", |ui| {
                        ribbon_row(ui, |ui| {
                            ui.menu_button("Matrix Operators", |ui| {
                                ui.label(
                                    egui::RichText::new("Matrix & Vector Operators").strong(),
                                );
                                ui.separator();
                                egui::Grid::new("ribbon_matrix_operators_grid")
                                    .num_columns(2)
                                    .spacing([6.0, 4.0])
                                    .show(ui, |ui| {
                                        for (idx, item) in MATRIX_OPERATORS.iter().enumerate() {
                                            if ui
                                                .button(format!("{}  {}", item.glyph, item.label))
                                                .on_hover_text(format!(
                                                    "{} (shortcut: {})",
                                                    item.label, item.shortcut
                                                ))
                                                .clicked()
                                            {
                                                ribbon_actions.push(
                                                    RibbonAction::InsertMatrixOperator(item.kind),
                                                );
                                                ui.close();
                                            }
                                            if (idx + 1) % 2 == 0 {
                                                ui.end_row();
                                            }
                                        }
                                    });
                            });
                        });
                        ribbon_row(ui, |ui| {
                            ui.label(
                                egui::RichText::new("Wrap active matrix")
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                            );
                        });
                    });
                }
                RibbonTab::Formatting => {
                    let target_name = if format_target.is_some() {
                        "Region"
                    } else {
                        "Worksheet"
                    };
                    ribbon_group(ui, "Number & Radix", |ui| {
                        ribbon_row(ui, |ui| {
                            ui.label(format!("Apply to: {target_name}"));
                            ui.menu_button(
                                format!(
                                    "Number: {}",
                                    number_style_label(active_result_format.number_style)
                                ),
                                |ui| {
                                    for style in [
                                        NumberStyle::General,
                                        NumberStyle::Decimal,
                                        NumberStyle::Scientific,
                                        NumberStyle::Engineering,
                                        NumberStyle::Percent,
                                        NumberStyle::Fraction,
                                    ] {
                                        if ui
                                            .selectable_label(
                                                active_result_format.number_style == style,
                                                number_style_label(style),
                                            )
                                            .clicked()
                                        {
                                            ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                                ResultFormatEdit::SetNumberStyle(Some(style)),
                                            ));
                                            ui.close();
                                        }
                                    }
                                    if format_target.is_some() {
                                        ui.separator();
                                        if ui.button("Inherit Worksheet").clicked() {
                                            ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                                ResultFormatEdit::SetNumberStyle(None),
                                            ));
                                            ui.close();
                                        }
                                    }
                                },
                            );
                            ui.menu_button(
                                format!("Radix: {}", radix_label(active_result_format.radix)),
                                |ui| {
                                    for radix in [
                                        Radix::Decimal,
                                        Radix::Binary,
                                        Radix::Octal,
                                        Radix::Hexadecimal,
                                    ] {
                                        if ui
                                            .selectable_label(
                                                active_result_format.radix == radix,
                                                radix_label(radix),
                                            )
                                            .clicked()
                                        {
                                            ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                                ResultFormatEdit::SetRadix(Some(radix)),
                                            ));
                                            ui.close();
                                        }
                                    }
                                },
                            );
                        });
                        ribbon_row(ui, |ui| {
                            ui.menu_button(
                                format!(
                                    "Complex: {}",
                                    complex_label(active_result_format.complex_display)
                                ),
                                |ui| {
                                    for display in [
                                        ComplexDisplay::CartesianI,
                                        ComplexDisplay::CartesianJ,
                                        ComplexDisplay::PolarRadians,
                                        ComplexDisplay::PolarPiRadians,
                                        ComplexDisplay::PolarDegrees,
                                    ] {
                                        if ui
                                            .selectable_label(
                                                active_result_format.complex_display == display,
                                                complex_label(display),
                                            )
                                            .clicked()
                                        {
                                            ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                                ResultFormatEdit::SetComplex(Some(display)),
                                            ));
                                            ui.close();
                                        }
                                    }
                                },
                            );
                            let mut trailing = active_result_format.show_trailing_zeros;
                            if ui
                                .checkbox(&mut trailing, "Trailing Zeros")
                                .on_hover_text("Show trailing zeros after the decimal point")
                                .changed()
                            {
                                ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                    ResultFormatEdit::SetTrailingZeros(Some(trailing)),
                                ));
                            }
                            let mut mixed = active_result_format.use_mixed_numbers;
                            if ui
                                .checkbox(&mut mixed, "Mixed")
                                .on_hover_text("Display improper fractions as mixed numbers")
                                .changed()
                            {
                                ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                    ResultFormatEdit::SetMixedNumbers(Some(mixed)),
                                ));
                            }
                        });
                    });
                    ribbon_group(ui, "Precision & Display", |ui| {
                        ribbon_row(ui, |ui| {
                            ui.label("Precision:");
                            if ui
                                .add_enabled(
                                    active_result_format.precision > 0,
                                    egui::Button::new("−"),
                                )
                                .on_hover_text("Decrease decimal places")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                    ResultFormatEdit::SetPrecision(Some(
                                        active_result_format.precision.saturating_sub(1),
                                    )),
                                ));
                            }
                            ui.label(
                                egui::RichText::new(active_result_format.precision.to_string())
                                    .strong(),
                            );
                            if ui
                                .add_enabled(
                                    active_result_format.precision < 15,
                                    egui::Button::new("+"),
                                )
                                .on_hover_text("Increase decimal places")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                    ResultFormatEdit::SetPrecision(Some(
                                        active_result_format
                                            .precision
                                            .saturating_add(1)
                                            .min(15),
                                    )),
                                ));
                            }
                            ui.menu_button("Matrix", |ui| {
                                ui.label(egui::RichText::new("Matrix Display").strong());
                                ui.separator();
                                let mut show_indices = active_result_format.matrix.show_indices;
                                if ui
                                    .checkbox(&mut show_indices, "Show Indices")
                                    .on_hover_text("Show row and column indices on matrix results")
                                    .changed()
                                {
                                    ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                        ResultFormatEdit::SetMatrixShowIndices(Some(show_indices)),
                                    ));
                                }
                                let mut expand_nested =
                                    active_result_format.matrix.expand_nested_arrays;
                                if ui
                                    .checkbox(&mut expand_nested, "Expand Nested Arrays")
                                    .changed()
                                {
                                    ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                        ResultFormatEdit::SetMatrixExpandNested(Some(
                                            expand_nested,
                                        )),
                                    ));
                                }
                            });
                        });
                        ribbon_row(ui, |ui| {
                            ui.menu_button("Thresholds", |ui| {
                                ui.label(egui::RichText::new("Display Thresholds").strong());
                                ui.separator();
                                let mut zero = active_result_format.zero_threshold;
                                ui.label("Zero threshold:");
                                if ui.add(egui::Slider::new(&mut zero, 0..=307)).changed() {
                                    ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                        ResultFormatEdit::SetZeroThreshold(Some(zero)),
                                    ));
                                }
                                let mut complex = active_result_format.complex_threshold;
                                ui.label("Complex threshold:");
                                if ui.add(egui::Slider::new(&mut complex, 0..=307)).changed() {
                                    ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                        ResultFormatEdit::SetComplexThreshold(Some(complex)),
                                    ));
                                }
                                let mut exp = active_result_format.exponential_threshold;
                                ui.label("Exponential threshold:");
                                if ui.add(egui::Slider::new(&mut exp, 0..=15)).changed() {
                                    ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                        ResultFormatEdit::SetExponentialThreshold(Some(exp)),
                                    ));
                                }
                            });
                            ui.menu_button(
                                format!("Labels: {}", active_label.label()),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new("Identifier Label Styling").strong(),
                                    );
                                    ui.separator();
                                    for &label in IdentifierLabel::ALL {
                                        if ui
                                            .selectable_label(active_label == label, label.label())
                                            .clicked()
                                        {
                                            ribbon_actions.push(RibbonAction::SetLabel(label));
                                            ui.close();
                                        }
                                    }
                                },
                            );
                            if ui
                                .add_enabled(
                                    custom_format_active || target_has_override,
                                    egui::Button::new("Clear Override"),
                                )
                                .on_hover_text("Clear per-region result formatting overrides")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::ResultFormatEdit(
                                    ResultFormatEdit::ClearAll,
                                ));
                            }
                        });
                    });
                }
                RibbonTab::Plots => {
                    let plot_enabled = active_plot.is_some() && !editing;
                    let plot_info = active_plot;
                    let active_kind = active_plot.map(|info| info.kind);
                    ribbon_group(ui, "Insert", |ui| {
                        ribbon_row(ui, |ui| {
                            if ui
                                .add_enabled(!editing, egui::Button::new("XY Plot"))
                                .on_hover_text(
                                    "Insert an interactive XY plot at the insertion point (Ctrl+2)",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::InsertXyPlot);
                            }
                            if ui
                                .add_enabled(!editing, egui::Button::new("Polar Plot"))
                                .on_hover_text(
                                    "Insert an interactive polar plot at the insertion point (Ctrl+4)",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::InsertPolarPlot);
                            }
                            if ui
                                .add_enabled(!editing, egui::Button::new("Contour"))
                                .on_hover_text(
                                    "Insert a 2D contour plot at the insertion point (Ctrl+5)",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::InsertContourPlot);
                            }
                            if ui
                                .add_enabled(!editing, egui::Button::new("3D Plot"))
                                .on_hover_text(
                                    "Insert an interactive 3D surface/mesh/scatter plot (Ctrl+3)",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::InsertPlot3DPlot);
                            }
                        });
                        ribbon_row(ui, |ui| {
                            ui.label(
                                egui::RichText::new("At cursor / insertion")
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                            );
                        });
                    });
                    ribbon_group(ui, "Trace", |ui| {
                        ribbon_row(ui, |ui| {
                            if ui
                                .add_enabled(plot_enabled, egui::Button::new("Add Trace"))
                                .on_hover_text("Add another trace expression row to the active plot")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::PlotAddTrace);
                            }
                            if ui
                                .add_enabled(
                                    plot_enabled
                                        && active_plot.is_some_and(|info| info.trace_count > 0),
                                    egui::Button::new("Remove Trace"),
                                )
                                .on_hover_text("Remove the active trace from the plot")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::PlotDeleteTrace);
                            }
                            if active_kind == Some(PlotKind::Plot3D) {
                                ui.add_enabled_ui(plot_enabled, |ui| {
                                    if ui
                                        .selectable_label(
                                            plot_info.is_some_and(|info| info.plot3d_wireframe),
                                            "Wireframe",
                                        )
                                        .on_hover_text("Toggle 3D wireframe edges")
                                        .clicked()
                                    {
                                        ribbon_actions
                                            .push(RibbonAction::PlotToggle3DWireframe);
                                    }
                                    if ui
                                        .selectable_label(
                                            plot_info
                                                .is_some_and(|info| info.plot3d_surface_fill),
                                            "Surface Fill",
                                        )
                                        .on_hover_text("Toggle shaded 3D surface fill")
                                        .clicked()
                                    {
                                        ribbon_actions
                                            .push(RibbonAction::PlotToggle3DSurfaceFill);
                                    }
                                });
                            } else if active_kind == Some(PlotKind::Contour) {
                                ui.add_enabled_ui(plot_enabled, |ui| {
                                    if ui
                                        .selectable_label(
                                            plot_info.is_some_and(|info| info.contour_filled),
                                            "Fill",
                                        )
                                        .on_hover_text("Toggle filled contour color bands")
                                        .clicked()
                                    {
                                        ribbon_actions
                                            .push(RibbonAction::PlotToggleContourFill);
                                    }
                                    if ui
                                        .selectable_label(
                                            plot_info.is_some_and(|info| info.contour_labels),
                                            "Labels",
                                        )
                                        .on_hover_text("Toggle contour value labels")
                                        .clicked()
                                    {
                                        ribbon_actions
                                            .push(RibbonAction::PlotToggleContourLabels);
                                    }
                                });
                            } else {
                                ui.add_enabled_ui(plot_enabled, |ui| {
                                    ui.menu_button("Trace Type", |ui| {
                                        if let Some(info) = plot_info {
                                            for &(style, label) in PLOT_TRACE_STYLES {
                                                if ui
                                                    .selectable_label(
                                                        info.trace_style == style,
                                                        label,
                                                    )
                                                    .clicked()
                                                {
                                                    ribbon_actions.push(
                                                        RibbonAction::PlotSetTraceStyle(style),
                                                    );
                                                    ui.close();
                                                }
                                            }
                                        }
                                    })
                                    .response
                                    .on_hover_text(
                                        "Trace rendering style (Line, Bar, Scatter, …)",
                                    );
                                    ui.menu_button("Line Style", |ui| {
                                        if let Some(info) = plot_info {
                                            for &(style, label) in PLOT_LINE_STYLES {
                                                if ui
                                                    .selectable_label(
                                                        info.line_style == style,
                                                        label,
                                                    )
                                                    .clicked()
                                                {
                                                    ribbon_actions.push(
                                                        RibbonAction::PlotSetLineStyle(style),
                                                    );
                                                    ui.close();
                                                }
                                            }
                                        }
                                    })
                                    .response
                                    .on_hover_text("Trace line dash style");
                                });
                            }
                        });
                        ribbon_row(ui, |ui| {
                            if active_kind == Some(PlotKind::Plot3D) {
                                ui.add_enabled_ui(plot_enabled, |ui| {
                                    if ui
                                        .selectable_label(
                                            plot_info
                                                .is_some_and(|info| info.plot3d_use_colormap),
                                            "Colormap",
                                        )
                                        .on_hover_text("Toggle colormap surface coloring")
                                        .clicked()
                                    {
                                        ribbon_actions
                                            .push(RibbonAction::PlotToggle3DColormap);
                                    }
                                    ui.menu_button("Palette", |ui| {
                                        if let Some(info) = plot_info {
                                            for &(colormap, label) in PLOT_COLORMAPS {
                                                if ui
                                                    .selectable_label(
                                                        info.plot3d_colormap == colormap,
                                                        label,
                                                    )
                                                    .clicked()
                                                {
                                                    ribbon_actions.push(
                                                        RibbonAction::PlotSet3DColormap(colormap),
                                                    );
                                                    ui.close();
                                                }
                                            }
                                        }
                                    })
                                    .response
                                    .on_hover_text("Select the 3D colormap palette");
                                    let perspective =
                                        plot_info.is_some_and(|info| info.plot3d_perspective);
                                    if ui
                                        .selectable_label(
                                            perspective,
                                            if perspective {
                                                "Perspective"
                                            } else {
                                                "Orthographic"
                                            },
                                        )
                                        .on_hover_text(
                                            "Toggle Perspective/Orthographic 3D projection",
                                        )
                                        .clicked()
                                    {
                                        ribbon_actions
                                            .push(RibbonAction::PlotToggle3DProjection);
                                    }
                                    if ui
                                        .selectable_label(
                                            plot_info
                                                .is_some_and(|info| info.plot3d_colorbar),
                                            "Colorbar",
                                        )
                                        .on_hover_text("Toggle 3D Z color bar legend")
                                        .clicked()
                                    {
                                        ribbon_actions
                                            .push(RibbonAction::PlotToggle3DColorbar);
                                    }
                                });
                            } else if active_kind == Some(PlotKind::Contour) {
                                ui.add_enabled_ui(plot_enabled, |ui| {
                                    if ui
                                        .selectable_label(
                                            plot_info
                                                .is_some_and(|info| info.contour_colorbar),
                                            "Colorbar",
                                        )
                                        .on_hover_text("Toggle contour color bar legend")
                                        .clicked()
                                    {
                                        ribbon_actions
                                            .push(RibbonAction::PlotToggleContourColorbar);
                                    }
                                });
                            } else {
                                ui.add_enabled_ui(plot_enabled, |ui| {
                                    ui.menu_button("Thickness", |ui| {
                                        if let Some(info) = plot_info {
                                            for &thickness in PLOT_THICKNESSES {
                                                let label = format_thickness(thickness);
                                                if ui
                                                    .selectable_label(
                                                        (info.thickness - thickness).abs()
                                                            < 1e-6,
                                                        label,
                                                    )
                                                    .clicked()
                                                {
                                                    ribbon_actions.push(
                                                        RibbonAction::PlotSetThickness(
                                                            thickness,
                                                        ),
                                                    );
                                                    ui.close();
                                                }
                                            }
                                        }
                                    })
                                    .response
                                    .on_hover_text("Trace line thickness in points");
                                    ui.menu_button("Symbol", |ui| {
                                        if let Some(info) = plot_info {
                                            for &(symbol, label) in PLOT_SYMBOLS {
                                                if ui
                                                    .selectable_label(
                                                        info.symbol == symbol,
                                                        label,
                                                    )
                                                    .clicked()
                                                {
                                                    ribbon_actions.push(
                                                        RibbonAction::PlotSetSymbol(symbol),
                                                    );
                                                    ui.close();
                                                }
                                            }
                                        }
                                    })
                                    .response
                                    .on_hover_text("Trace point symbol marker");
                                    ui.menu_button("Color", |ui| {
                                        if let Some(info) = plot_info {
                                            for &(label, color) in PLOT_COLORS {
                                                let text = egui::RichText::new(format!(
                                                    "■ {label}"
                                                ))
                                                .color(Color32::from_rgb(
                                                    color.r, color.g, color.b,
                                                ));
                                                if ui
                                                    .selectable_label(info.color == color, text)
                                                    .clicked()
                                                {
                                                    ribbon_actions.push(
                                                        RibbonAction::PlotSetColor(color),
                                                    );
                                                    ui.close();
                                                }
                                            }
                                        }
                                    })
                                    .response
                                    .on_hover_text("Trace color");
                                    if ui
                                        .selectable_label(
                                            plot_info.is_some_and(|info| info.legend_visible),
                                            "Legend",
                                        )
                                        .on_hover_text("Toggle the plot legend")
                                        .clicked()
                                    {
                                        ribbon_actions.push(RibbonAction::PlotToggleLegend);
                                    }
                                });
                            }
                        });
                    });
                    ribbon_group(ui, "Axes & Style", |ui| {
                        ribbon_row(ui, |ui| {
                            ui.add_enabled_ui(plot_enabled, |ui| {
                                if ui
                                    .selectable_label(
                                        plot_info.is_some_and(|info| info.log_x),
                                        "Log Scale X",
                                    )
                                    .on_hover_text(
                                        "Toggle base-10 logarithmic X/θ axis scaling",
                                    )
                                    .clicked()
                                {
                                    ribbon_actions.push(RibbonAction::PlotToggleLogX);
                                }
                                if ui
                                    .selectable_label(
                                        plot_info.is_some_and(|info| info.log_y),
                                        "Log Scale Y",
                                    )
                                    .on_hover_text(
                                        "Toggle base-10 logarithmic Y/r axis scaling",
                                    )
                                    .clicked()
                                {
                                    ribbon_actions.push(RibbonAction::PlotToggleLogY);
                                }
                                let boxed = plot_info.is_none_or(|info| info.boxed);
                                if ui
                                    .selectable_label(
                                        false,
                                        if boxed { "Boxed" } else { "Crossed" },
                                    )
                                    .on_hover_text("Toggle Crossed/Boxed axis style")
                                    .clicked()
                                {
                                    ribbon_actions.push(RibbonAction::PlotToggleBoxedCrossed);
                                }
                                let gridlines = plot_info
                                    .is_some_and(|info| info.gridlines_x || info.gridlines_y);
                                if ui
                                    .selectable_label(gridlines, "Gridlines")
                                    .on_hover_text("Toggle plot gridlines")
                                    .clicked()
                                {
                                    ribbon_actions.push(RibbonAction::PlotToggleGridlines);
                                }
                            });
                        });
                        ribbon_row(ui, |ui| {
                            ui.add_enabled_ui(plot_enabled, |ui| {
                                ui.menu_button("Markers", |ui| {
                                    if ui.button("Vertical Marker").clicked() {
                                        ribbon_actions
                                            .push(RibbonAction::PlotAddVerticalMarker);
                                        ui.close();
                                    }
                                    if ui.button("Horizontal Marker").clicked() {
                                        ribbon_actions
                                            .push(RibbonAction::PlotAddHorizontalMarker);
                                        ui.close();
                                    }
                                    if ui
                                        .add_enabled(
                                            plot_info.is_some_and(|info| info.marker_count > 0),
                                            egui::Button::new("Clear Markers"),
                                        )
                                        .clicked()
                                    {
                                        ribbon_actions.push(RibbonAction::PlotClearMarkers);
                                        ui.close();
                                    }
                                })
                                .response
                                .on_hover_text(
                                    "Add or clear vertical/horizontal marker lines",
                                );
                                if ui
                                    .selectable_label(plot_crosshair, "Crosshair")
                                    .on_hover_text(
                                        "Toggle live hover crosshair and coordinate readout",
                                    )
                                    .clicked()
                                {
                                    ribbon_actions.push(RibbonAction::PlotToggleCrosshair);
                                }
                                if ui
                                    .selectable_label(
                                        plot_info.is_some_and(|info| info.show_axis_expressions),
                                        "Axis Expr",
                                    )
                                    .on_hover_text(
                                        "Toggle inline axis-expression placeholders",
                                    )
                                    .clicked()
                                {
                                    ribbon_actions
                                        .push(RibbonAction::PlotToggleAxisExpressions);
                                }
                            });
                        });
                    });
                }
                RibbonTab::Document => {
                    ribbon_group(ui, "Pages", |ui| {
                        ribbon_row(ui, |ui| {
                            if ui
                                .add_enabled(
                                    current_page > 0,
                                    icon_button(Icon::PagePrev, "Prev page"),
                                )
                                .on_hover_text("Previous page (PageUp)")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::PrevPage);
                            }
                            ui.label(format!("Page {}/{}", current_page + 1, page_count));
                            if ui
                                .add_enabled(
                                    current_page + 1 < page_count,
                                    icon_button(Icon::PageNext, "Next page"),
                                )
                                .on_hover_text("Next page (PageDown)")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::NextPage);
                            }
                            if ui
                                .add(icon_button(Icon::PageAdd, "Add page"))
                                .on_hover_text(
                                    "Add a page using the current page setup after the active page",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::AddPage);
                            }
                            if ui
                                .add_enabled(
                                    page_count > 1,
                                    icon_button(Icon::PageRemove, "Remove page"),
                                )
                                .on_hover_text(
                                    "Remove the active page, keeping at least one page",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::RemovePage);
                            }
                        });
                        ribbon_row(ui, |ui| {
                            if ui
                                .selectable_label(
                                    page_presentation.view_mode == PageViewMode::Page,
                                    "Page View",
                                )
                                .on_hover_text("Paginated paper sheets view")
                                .clicked()
                            {
                                ribbon_actions
                                    .push(RibbonAction::SetPageViewMode(PageViewMode::Page));
                            }
                            if ui
                                .selectable_label(
                                    page_presentation.view_mode == PageViewMode::Draft,
                                    "Draft View",
                                )
                                .on_hover_text(
                                    "Continuous Draft View showing printable page boundary and non-printable scratch gutter",
                                )
                                .clicked()
                            {
                                ribbon_actions
                                    .push(RibbonAction::SetPageViewMode(PageViewMode::Draft));
                            }
                            if ui
                                .selectable_label(
                                    page_presentation.grid_size == GridSize::Standard,
                                    "Standard",
                                )
                                .on_hover_text("Standard 0.2 in (14.4 pt) grid")
                                .clicked()
                            {
                                ribbon_actions
                                    .push(RibbonAction::SetGridSize(GridSize::Standard));
                            }
                            if ui
                                .selectable_label(
                                    page_presentation.grid_size == GridSize::Fine,
                                    "Fine",
                                )
                                .on_hover_text("Fine 0.1 in (7.2 pt) grid")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::SetGridSize(GridSize::Fine));
                            }
                        });
                    });
                    ribbon_group(ui, "Layout & Chrome", |ui| {
                        ribbon_row(ui, |ui| {
                            if ui
                                .add(icon_button(Icon::PageSetup, "Page setup…"))
                                .on_hover_text(format!(
                                    "Page size, orientation and margins (Ctrl/Cmd+Shift+P) · current: {page_setup_summary}"
                                ))
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::OpenPageSetup);
                            }
                            if ui
                                .button("Header")
                                .on_hover_text(
                                    "Edit header fields (or double-click the top page margin band)",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::EditHeader);
                            }
                            if ui
                                .button("Footer")
                                .on_hover_text(
                                    "Edit footer fields (or double-click the bottom page margin band)",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::EditFooter);
                            }
                            if ui
                                .add(icon_button(Icon::Theme, &theme_label))
                                .on_hover_text("Cycle appearance theme: System, Light, Dark")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::CycleTheme);
                            }
                            if ui
                                .add(icon_button(Icon::Preferences, "Display…"))
                                .on_hover_text(
                                    "Theme and reduce-motion preferences (Ctrl/Cmd+,)",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::OpenDisplaySettings);
                            }
                        });
                        ribbon_row(ui, |ui| {
                            let mut grid_on = show_grid;
                            if ui
                                .checkbox(&mut grid_on, "Grid")
                                .on_hover_text("Toggle worksheet layout grid")
                                .changed()
                            {
                                ribbon_actions.push(RibbonAction::ToggleShowGrid);
                            }
                            let mut page_frame = page_presentation.show_page_frame;
                            if ui
                                .checkbox(&mut page_frame, "Page Frame")
                                .on_hover_text("Show the printable page frame overlay")
                                .changed()
                            {
                                ribbon_actions.push(RibbonAction::TogglePageFrame);
                            }
                        });
                    });
                    ribbon_group(ui, "Insert & Area", |ui| {
                        ribbon_row(ui, |ui| {
                            if ui
                                .button("Collapsible Area")
                                .on_hover_text(
                                    "Insert a full-width collapsible area band (Ctrl+Shift+A)",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::InsertCollapsibleArea);
                            }
                            if ui
                                .button("Page Break")
                                .on_hover_text("Insert a forced page break")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::InsertPageBreak);
                            }
                            if ui
                                .button("Image…")
                                .on_hover_text("Insert a PNG or JPEG image region")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::InsertImage);
                            }
                            if ui
                                .button("Input Table")
                                .on_hover_text(
                                    "Insert an input table whose columns define column vectors",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::InsertInputTable);
                            }
                            if ui
                                .button("Solve Block")
                                .on_hover_text(
                                    "Insert a Solve Block container with Guess Values, Constraints and Solver sections (Ctrl+7)",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::InsertSolveBlock);
                            }
                        });
                        ribbon_row(ui, |ui| {
                            let collapse_label = if selected_area_collapsed {
                                "Expand Area"
                            } else {
                                "Collapse Area"
                            };
                            if ui
                                .add_enabled(
                                    selected_area_id.is_some(),
                                    egui::Button::new(collapse_label),
                                )
                                .on_hover_text("Collapse or expand the selected collapsible area")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::ToggleAreaCollapse);
                            }
                            if ui
                                .add_enabled(
                                    selected_area_id.is_some(),
                                    egui::Button::new("Area Border"),
                                )
                                .on_hover_text("Toggle the selected area's border visibility")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::ToggleAreaBorder);
                            }
                            let lock_label = if selected_area_locked {
                                "Unlock Area"
                            } else {
                                "Lock Area"
                            };
                            if ui
                                .add_enabled(
                                    selected_area_id.is_some(),
                                    egui::Button::new(lock_label),
                                )
                                .on_hover_text("Toggle the selected area's lock state")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::ToggleAreaLock);
                            }
                            let mut show_border = selected_show_border;
                            if ui
                                .add_enabled(
                                    selected.is_some(),
                                    egui::Checkbox::new(&mut show_border, "Show Border"),
                                )
                                .on_hover_text("Toggle the selected region's visible border")
                                .changed()
                            {
                                ribbon_actions.push(RibbonAction::ToggleShowBorder);
                            }
                        });
                    });
                    ribbon_group(ui, "Arrange", |ui| {
                        ribbon_row(ui, |ui| {
                            for &edge in AlignmentEdge::ALL {
                                if ui
                                    .add_enabled(
                                        selected_count >= 2,
                                        egui::Button::new(edge.label()),
                                    )
                                    .on_hover_text(format!(
                                        "{} of the selected regions",
                                        edge.label()
                                    ))
                                    .clicked()
                                {
                                    ribbon_actions.push(RibbonAction::AlignSelection(edge));
                                }
                            }
                        });
                        ribbon_row(ui, |ui| {
                            for &axis in SeparationAxis::ALL {
                                if ui
                                    .add_enabled(
                                        selected_count >= 2,
                                        egui::Button::new(axis.label()),
                                    )
                                    .on_hover_text(format!(
                                        "Separate overlapping regions {}",
                                        match axis {
                                            SeparationAxis::Horizontal => "horizontally",
                                            SeparationAxis::Vertical => "vertically",
                                        }
                                    ))
                                    .clicked()
                                {
                                    ribbon_actions.push(RibbonAction::SeparateSelection(axis));
                                }
                            }
                        });
                    });
                }
                RibbonTab::Calculation => {
                    ribbon_group(ui, "Calculate", |ui| {
                        ribbon_row(ui, |ui| {
                            if ui
                                .button("Calculate Now (F5)")
                                .on_hover_text("Calculate pending/stale regions now (F5/F9)")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::CalculateNow);
                            }
                            let mut auto_calc = calculation.auto_recalculate;
                            if ui
                                .checkbox(&mut auto_calc, "Auto Calculation")
                                .on_hover_text("Recalculate regions automatically after edits")
                                .changed()
                            {
                                ribbon_actions.push(RibbonAction::ToggleAutoCalculation);
                            }
                            let mut disabled = selected_disabled;
                            if ui
                                .add_enabled(
                                    selected.is_some(),
                                    egui::Checkbox::new(&mut disabled, "Disable Region"),
                                )
                                .on_hover_text(
                                    "Dim and skip the selected region during calculation",
                                )
                                .changed()
                            {
                                ribbon_actions.push(RibbonAction::ToggleDisableRegion);
                            }
                        });
                        ribbon_row(ui, |ui| {
                            if ui
                                .button("Stop All Calculations")
                                .on_hover_text("Cancel all pending calculations")
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::StopAllCalculations);
                            }
                            let mut strict = calculation.strict_singularity_check;
                            if ui
                                .checkbox(&mut strict, "Strict Singularity")
                                .on_hover_text("Check matrix singularity strictly")
                                .changed()
                            {
                                ribbon_actions.push(RibbonAction::ToggleStrictSingularity);
                            }
                            let mut symbolic =
                                calculation.units_in_symbolics || calculation.constants_in_symbolics;
                            if ui
                                .checkbox(&mut symbolic, "Units/Constants in Symbolics")
                                .on_hover_text("Bind unit and constant definitions in symbolics")
                                .changed()
                            {
                                ribbon_actions
                                    .push(RibbonAction::ToggleSymbolicUnitsConstants);
                            }
                        });
                    });
                    ribbon_group(ui, "Variables", |ui| {
                        ribbon_row(ui, |ui| {
                            ui.label("ORIGIN");
                            for origin_value in [0_i32, 1_i32] {
                                if ui
                                    .selectable_label(
                                        calculation.origin == origin_value,
                                        origin_value.to_string(),
                                    )
                                    .on_hover_text(format!(
                                        "Set built-in array ORIGIN to {origin_value}"
                                    ))
                                    .clicked()
                                {
                                    ribbon_actions
                                        .push(RibbonAction::SetOrigin(origin_value));
                                }
                            }
                            ui.separator();
                            ui.label("TOL");
                            let mut tol = calculation.tol;
                            if ui
                                .add(
                                    egui::DragValue::new(&mut tol)
                                        .speed(0.0001)
                                        .range(0.0..=1.0)
                                        .fixed_decimals(6),
                                )
                                .on_hover_text("Convergence tolerance TOL (0..=1)")
                                .changed()
                            {
                                ribbon_actions.push(RibbonAction::SetTol(tol));
                            }
                            ui.label("CTOL");
                            let mut ctol = calculation.ctol;
                            if ui
                                .add(
                                    egui::DragValue::new(&mut ctol)
                                        .speed(0.0001)
                                        .range(0.0..=1.0)
                                        .fixed_decimals(6),
                                )
                                .on_hover_text("Solve-block constraint tolerance CTOL (0..=1)")
                                .changed()
                            {
                                ribbon_actions.push(RibbonAction::SetCtol(ctol));
                            }
                        });
                        ribbon_row(ui, |ui| {
                            ui.label("Random Seed");
                            let mut seed = calculation.random_seed;
                            if ui
                                .add(egui::DragValue::new(&mut seed).speed(1.0))
                                .on_hover_text("Deterministic random seed")
                                .changed()
                            {
                                ribbon_actions.push(RibbonAction::SetRandomSeed(seed));
                            }
                            ui.label(
                                egui::RichText::new(settings_summary(&calculation))
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                            );
                        });
                    });
                    ribbon_group(ui, "Units & Errors", |ui| {
                        ribbon_row(ui, |ui| {
                            ui.label("Unit System");
                            for &setting in UnitSystemSetting::ALL {
                                if ui
                                    .selectable_label(unit_system == setting, setting.label())
                                    .on_hover_text(format!(
                                        "Display results in {} units",
                                        setting.label()
                                    ))
                                    .clicked()
                                {
                                    ribbon_actions.push(RibbonAction::SetUnitSystem(setting));
                                }
                            }
                        });
                        ribbon_row(ui, |ui| {
                            ui.label("Error Tracing");
                            for &navigation in ErrorNavigation::ALL {
                                if ui
                                    .button(navigation.label())
                                    .on_hover_text(format!(
                                        "{} (failing regions: {error_count})",
                                        navigation.label()
                                    ))
                                    .clicked()
                                {
                                    ribbon_actions.push(RibbonAction::ErrorTrace(navigation));
                                }
                            }
                            ui.label(format!("{error_count} error(s)"));
                        });
                    });
                }
                RibbonTab::Functions => {
                    let category_menu =
                        |ui: &mut egui::Ui,
                         group: FunctionBrowserGroup,
                         actions: &mut Vec<RibbonAction>| {
                            ui.menu_button(group.label(), |ui| {
                                ui.label(egui::RichText::new(group.label()).strong());
                                ui.separator();
                                egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                                    let mut count = 0usize;
                                    for doc in group.docs() {
                                        count += 1;
                                        if ui
                                            .add(
                                                egui::Button::new(format!(
                                                    "{}  ·  {}",
                                                    doc.name, doc.signature
                                                ))
                                                .min_size(Vec2::new(260.0, 22.0)),
                                            )
                                            .on_hover_text(doc.summary)
                                            .clicked()
                                        {
                                            actions.push(RibbonAction::InsertFunction(doc.name));
                                            ui.close();
                                        }
                                    }
                                    if count == 0 {
                                        ui.label("No functions in this category");
                                    }
                                });
                            });
                        };
                    ribbon_group(ui, "Browser", |ui| {
                        ribbon_row(ui, |ui| {
                            let browser_open = self.functions_browser.is_open();
                            if ui
                                .selectable_label(browser_open, "All Functions")
                                .on_hover_text(
                                    "Toggle the searchable All Functions side panel with signatures and descriptions (F2)",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::ToggleFunctionsBrowser);
                            }
                        });
                        ribbon_row(ui, |ui| {
                            ui.label(
                                egui::RichText::new("Search, signatures, descriptions")
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                            );
                        });
                    });
                    ribbon_group(ui, "Categories", |ui| {
                        ribbon_row(ui, |ui| {
                            for &group in &FunctionBrowserGroup::ALL[..8] {
                                category_menu(ui, group, &mut ribbon_actions);
                            }
                        });
                        ribbon_row(ui, |ui| {
                            for &group in &FunctionBrowserGroup::ALL[8..] {
                                category_menu(ui, group, &mut ribbon_actions);
                            }
                        });
                    });
                }
                RibbonTab::InputOutput => {
                    ribbon_group(ui, "Data & Include", |ui| {
                        ribbon_row(ui, |ui| {
                            for kind in [DataImportKind::Csv, DataImportKind::Excel] {
                                if ui
                                    .button(kind.label())
                                    .on_hover_text(format!(
                                        "Pick a file and insert a {} definition in the worksheet folder",
                                        kind.function_name()
                                    ))
                                    .clicked()
                                {
                                    ribbon_actions.push(RibbonAction::InsertDataImport(kind));
                                }
                            }
                            if ui
                                .button("Include Worksheet…")
                                .on_hover_text(
                                    "Insert an Include Worksheet region importing definitions from a .mcrab file",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::InsertIncludeWorksheet);
                            }
                            if ui
                                .button("Reload Includes")
                                .on_hover_text(
                                    "Reload included worksheet definitions from disk and recalculate",
                                )
                                .clicked()
                            {
                                ribbon_actions.push(RibbonAction::ReloadIncludes);
                            }
                        });
                        ribbon_row(ui, |ui| {
                            ui.label(
                                egui::RichText::new(format!(
                                    "IO sandbox: {}",
                                    controls::worksheet_base_dir(self.document.path.as_deref())
                                        .display()
                                ))
                                .small()
                                .color(ui.visuals().weak_text_color()),
                            );
                        });
                    });
                    ribbon_group(ui, "Input Controls", |ui| {
                        ribbon_row(ui, |ui| {
                            for &tool in InputControlTool::ALL {
                                if ui
                                    .button(tool.label())
                                    .on_hover_text(format!(
                                        "Insert an interactive {} control bound to a worksheet variable",
                                        tool.label()
                                    ))
                                    .clicked()
                                {
                                    ribbon_actions
                                        .push(RibbonAction::InsertInputControl(tool));
                                }
                            }
                        });
                        ribbon_row(ui, |ui| {
                            ui.label(
                                egui::RichText::new("Bound to worksheet variables")
                                    .small()
                                    .color(ui.visuals().weak_text_color()),
                            );
                        });
                    });
                }
            });

            if let Some(snapshot) = &recovery_first {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let extra = if recovery_count > 1 {
                        format!(" (+{} more)", recovery_count - 1)
                    } else {
                        String::new()
                    };
                    ui.label(format!(
                        "Unsaved recovery snapshot: {} from {} unix seconds{extra}",
                        snapshot.display_name(),
                        snapshot.timestamp_secs
                    ));
                    if ui
                        .button("Restore snapshot")
                        .on_hover_text("Recover this autosaved worksheet as an unsaved document")
                        .clicked()
                    {
                        recovery_restore = true;
                    }
                    if ui
                        .button("Discard snapshot")
                        .on_hover_text("Delete this recovery snapshot")
                        .clicked()
                    {
                        recovery_discard = true;
                    }
                });
            }
        });

        if recovery_restore && self.restore_recovery() {
            // Defer the next autosave tick so a just-restored snapshot is not
            // immediately rewritten in the same frame.
            self.last_autosave_ms = now_ms;
        }
        if recovery_discard {
            self.discard_recovery();
        }
        if let Some(path) = open_recent {
            if path.exists() {
                self.open_path(&path);
            } else {
                self.status_error =
                    Some(format!("Recent file no longer exists: {}", path.display()));
                self.preferences.recent_files.retain(|item| item != &path);
                self.persist_preferences();
            }
        }
        for action in ribbon_actions {
            self.handle_ribbon_action(action, &ctx);
        }
        for action in text_actions {
            self.apply_text_format_action(action);
        }
        if open_hyperlink {
            self.open_hyperlink_dialog();
        }
        if insert_inline_math {
            self.insert_rich_embedded_math();
        }
        self.sync_sheet_if_needed();
        self.update_window_title(&ctx);
        self.show_splash(&ctx);

        if self.preferences.autosave
            && self.autosave_dir.is_some()
            && (self.document.dirty || self.editor.dirty())
            && now_ms.saturating_sub(self.last_autosave_ms) >= AUTOSAVE_INTERVAL_MS
        {
            self.last_autosave_ms = now_ms;
            let _ = self.autosave_now();
        }

        let error_text = self.status_error.clone();
        let notice_text = self.status_notice.clone();
        let document_name = self.document.display_name();
        let dirty_marker = if self.document.dirty { " *" } else { "" };
        let region_count = self.sheet.regions.len();
        let selected = self.model.selected_region;
        let active_region = self.editor.active_region();
        let zoom = self.model.view.zoom();
        let state_summary = self.sheet.state_summary();
        let eval_status = format!(
            "{} ok · {} stale · {} pending · {} error(s)",
            state_summary.ok, state_summary.stale, state_summary.pending, state_summary.errors
        );
        let page_status = format!("Page {}/{}", self.current_page + 1, self.page_count());
        let placement_status = self
            .placement
            .map(|tool| format!(" · {}", tool.placement_hint()));
        let mut status_actions: Vec<RibbonAction> = Vec::new();

        egui::Panel::bottom("mathcrab_status").show(ui, |ui| {
            let status_palette = Palette::for_theme(ui.visuals().dark_mode);
            if let Some(error) = &error_text {
                dismiss_error = status_banner(
                    ui,
                    &format!("Error: {error}"),
                    status_palette.status_error,
                    egui::accesskit::Live::Assertive,
                    "Error notification. Activate Dismiss to clear the message.",
                    "Dismiss the error message",
                );
                return;
            }
            if let Some(notice) = &notice_text {
                dismiss_notice = status_banner(
                    ui,
                    notice,
                    status_palette.status_success,
                    egui::accesskit::Live::Polite,
                    "Status notification.",
                    "Dismiss the status notice",
                );
                return;
            }
            // No banner: forget the last message so showing the same one
            // again still triggers the re-layout pass in `status_banner`.
            ui.ctx()
                .data_mut(|data| data.remove_temp::<u64>(status_banner_hash_id()));
            ui.horizontal(|ui| {
                let status_text = if let Some(region_id) = active_region {
                    format!(
                        "{document_name}{dirty_marker} · {region_count} region(s) · Editing region {region_id} (Esc to finish) · {page_status} · {eval_status}"
                    )
                } else {
                    let selection = selected
                        .map_or_else(|| "No selection".to_string(), |id| format!("Region {id}"));
                    format!(
                        "{document_name}{dirty_marker} · {region_count} region(s) · {selection} · {page_status} · {eval_status}{}",
                        placement_status.as_deref().unwrap_or("")
                    )
                };
                let response = ui.label(status_text);
                ui.ctx().accesskit_node_builder(response.id, |node| {
                    node.set_live(egui::accesskit::Live::Polite);
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(format!("{zoom_percent}%"))
                        .on_hover_text("Reset zoom to 100% (Ctrl/Cmd+0)")
                        .clicked()
                    {
                        status_actions.push(RibbonAction::ZoomReset);
                    }
                    if ui
                        .add(icon_button(Icon::ZoomIn, "Zoom +"))
                        .on_hover_text("Zoom in (Ctrl/Cmd+Plus)")
                        .clicked()
                    {
                        status_actions.push(RibbonAction::ZoomIn);
                    }
                    let mut zoom_pct = (zoom * 100.0).clamp(25.0, 400.0);
                    let slider = egui::Slider::new(&mut zoom_pct, 25.0..=400.0)
                        .show_value(false)
                        .trailing_fill(true)
                        .fixed_decimals(0);
                    ui.spacing_mut().slider_width = 96.0;
                    if ui
                        .add(slider)
                        .on_hover_text("Zoom level (25%–400%)")
                        .changed()
                    {
                        status_actions.push(RibbonAction::SetZoom(zoom_pct / 100.0));
                    }
                    if ui
                        .add(icon_button(Icon::ZoomOut, "Zoom −"))
                        .on_hover_text("Zoom out (Ctrl/Cmd+Minus)")
                        .clicked()
                    {
                        status_actions.push(RibbonAction::ZoomOut);
                    }
                });
            });
        });
        for action in status_actions {
            self.handle_ribbon_action(action, &ctx);
        }
        if dismiss_error {
            self.status_error = None;
        }
        if dismiss_notice {
            self.status_notice = None;
        }

        let mut browser_actions: Vec<RibbonAction> = Vec::new();
        if self.functions_browser.is_open() {
            egui::Panel::right("mathcrab_functions_browser_panel")
                .resizable(true)
                .default_size(360.0)
                .show(ui, |ui| {
                    self.show_functions_browser_panel(ui, &mut browser_actions);
                });
        }
        for action in browser_actions {
            self.handle_ribbon_action(action, &ctx);
        }

        egui::CentralPanel::default().show(ui, |ui| {
            self.paint_canvas(ui);
        });
        self.show_dialogs(&ctx);
    }

    fn handle_ribbon_action(&mut self, action: RibbonAction, ctx: &egui::Context) {
        match action {
            RibbonAction::New => self.new_blank(),
            RibbonAction::Open => {
                self.open_with_dialog();
            }
            RibbonAction::Save => {
                self.save();
            }
            RibbonAction::SaveAs => {
                self.save_as_with_dialog();
            }
            RibbonAction::ExportPdfAll => {
                self.export_pdf_with_dialog(PageSelection::AllPages);
            }
            RibbonAction::ExportPdfCurrent => {
                self.export_current_page_with_dialog();
            }
            RibbonAction::ExportHtml => {
                self.export_html_with_dialog();
            }
            RibbonAction::ExportRtf => {
                self.export_rtf_with_dialog();
            }
            RibbonAction::PrintPdf => {
                self.print_or_open_pdf(PageSelection::AllPages);
            }
            RibbonAction::Undo => {
                self.perform_undo();
            }
            RibbonAction::Redo => {
                self.perform_redo();
            }
            RibbonAction::InsertMath => {
                if self.placement == Some(RegionTool::Math) {
                    self.placement = None;
                } else {
                    self.begin_placement(RegionTool::Math);
                }
            }
            RibbonAction::InsertTextBox => {
                if self.placement == Some(RegionTool::RichText) {
                    self.placement = None;
                } else {
                    self.begin_placement(RegionTool::RichText);
                }
            }
            RibbonAction::InsertTextBlock => {
                self.create_text_block_on_current_page();
            }
            RibbonAction::DuplicateRegion => {
                self.duplicate_selected_region();
            }
            RibbonAction::DeleteRegion => {
                self.delete_selected_region();
            }
            RibbonAction::InsertOperator(kind) => {
                self.insert_ribbon_operator(kind);
            }
            RibbonAction::InsertGreek(glyph) => {
                self.insert_ribbon_greek(glyph);
            }
            RibbonAction::InsertUnit(symbol) => {
                self.insert_ribbon_unit(symbol);
            }
            RibbonAction::SetNumberFormat(style) => {
                self.ribbon_state.number_format = style;
                self.structure_revision = self.structure_revision.wrapping_add(1);
            }
            RibbonAction::SetPrecision(precision) => {
                self.ribbon_state.set_precision(precision);
                self.document.worksheet.settings.precision = self.ribbon_state.precision as u8;
                self.structure_revision = self.structure_revision.wrapping_add(1);
            }
            RibbonAction::ToggleSimplifyUnits => {
                self.ribbon_state.simplify_units = !self.ribbon_state.simplify_units;
                self.structure_revision = self.structure_revision.wrapping_add(1);
            }
            RibbonAction::ToggleUnicodeExponents => {
                self.ribbon_state.unicode_exponents = !self.ribbon_state.unicode_exponents;
                self.structure_revision = self.structure_revision.wrapping_add(1);
            }
            RibbonAction::ToggleShowGrid => {
                self.preferences.show_grid = !self.preferences.show_grid;
                self.persist_preferences();
            }
            RibbonAction::AddPage => {
                self.add_page_current();
            }
            RibbonAction::RemovePage => {
                self.remove_current_page();
            }
            RibbonAction::PrevPage => {
                self.prev_page();
            }
            RibbonAction::NextPage => {
                self.next_page();
            }
            RibbonAction::OpenPageSetup => {
                self.open_page_setup_dialog();
            }
            RibbonAction::OpenDisplaySettings => {
                self.open_display_dialog();
            }
            RibbonAction::OpenShortcutsHelp => {
                self.open_shortcuts_dialog();
            }
            RibbonAction::OpenAbout => {
                self.open_about_dialog();
            }
            RibbonAction::ZoomIn => {
                self.zoom_from_center(1.1);
            }
            RibbonAction::ZoomOut => {
                self.zoom_from_center(1.0 / 1.1);
            }
            RibbonAction::ZoomReset => {
                self.model.view.reset();
                self.sync_zoom_preference();
            }
            RibbonAction::SetZoom(target) => {
                let current = self.model.view.zoom().max(0.01);
                let factor = (target / current).clamp(0.1, 16.0);
                self.zoom_from_center(factor);
            }
            RibbonAction::CycleTheme => {
                self.preferences.theme = self.preferences.theme.next();
                self.persist_preferences();
                self.apply_theme(ctx);
                self.apply_display_preferences(ctx);
            }
            RibbonAction::RecalculateNow => {
                self.force_recalculate();
            }
            RibbonAction::OpenFind => {
                self.open_find_panel(false);
            }
            RibbonAction::OpenReplace => {
                self.open_find_panel(true);
            }
            RibbonAction::SetPageViewMode(mode) => {
                self.set_page_view_mode(mode);
            }
            RibbonAction::SetGridSize(size) => {
                self.set_grid_size(size);
            }
            RibbonAction::TogglePageFrame => {
                self.toggle_page_frame();
            }
            RibbonAction::EditHeader => {
                self.begin_header_footer_edit(HeaderFooterBand::Header);
            }
            RibbonAction::EditFooter => {
                self.begin_header_footer_edit(HeaderFooterBand::Footer);
            }
            RibbonAction::InsertCollapsibleArea => {
                self.insert_collapsible_area();
            }
            RibbonAction::ToggleAreaCollapse => {
                if let Some(area_id) = self.selected_area_id() {
                    self.toggle_area_collapsed(area_id);
                }
            }
            RibbonAction::ToggleAreaBorder => {
                if let Some(area_id) = self.selected_area_id() {
                    self.toggle_area_border(area_id);
                }
            }
            RibbonAction::ToggleAreaLock => {
                if let Some(area_id) = self.selected_area_id() {
                    self.toggle_area_locked(area_id);
                }
            }
            RibbonAction::InsertPageBreak => {
                self.insert_page_break();
            }
            RibbonAction::InsertImage => {
                self.insert_image_with_dialog();
            }
            RibbonAction::InsertInputTable => {
                self.insert_input_table();
            }
            RibbonAction::InsertSolveBlock => {
                self.insert_solve_block();
            }
            RibbonAction::ToggleShowBorder => {
                self.toggle_show_border_selected();
            }
            RibbonAction::AlignSelection(edge) => {
                self.align_selected(edge);
            }
            RibbonAction::SeparateSelection(axis) => {
                self.separate_selected(axis);
            }
            RibbonAction::CalculateNow => {
                self.force_recalculate();
            }
            RibbonAction::ToggleAutoCalculation => {
                self.toggle_auto_calculation();
            }
            RibbonAction::ToggleDisableRegion => {
                self.toggle_disable_selected_region();
            }
            RibbonAction::StopAllCalculations => {
                self.stop_all_calculations();
            }
            RibbonAction::SetOrigin(origin) => {
                self.set_origin(origin);
            }
            RibbonAction::SetTol(tol) => {
                self.set_tol(tol);
            }
            RibbonAction::SetCtol(ctol) => {
                self.set_ctol(ctol);
            }
            RibbonAction::SetRandomSeed(seed) => {
                self.set_random_seed(seed);
            }
            RibbonAction::ToggleStrictSingularity => {
                let next = !self.document.worksheet.calculation.strict_singularity_check;
                self.set_strict_singularity(next);
            }
            RibbonAction::ToggleSymbolicUnitsConstants => {
                let current = self.document.worksheet.calculation.units_in_symbolics
                    || self.document.worksheet.calculation.constants_in_symbolics;
                self.set_units_constants_in_symbolics(!current);
            }
            RibbonAction::SetUnitSystem(setting) => {
                self.set_unit_system(setting);
            }
            RibbonAction::ErrorTrace(navigation) => {
                self.navigate_error(navigation);
            }
            RibbonAction::InsertXyPlot
            | RibbonAction::InsertPolarPlot
            | RibbonAction::InsertContourPlot
            | RibbonAction::InsertPlot3DPlot
            | RibbonAction::PlotToggleContourFill
            | RibbonAction::PlotToggleContourLabels
            | RibbonAction::PlotToggleContourColorbar
            | RibbonAction::PlotToggle3DWireframe
            | RibbonAction::PlotToggle3DSurfaceFill
            | RibbonAction::PlotToggle3DColormap
            | RibbonAction::PlotSet3DColormap(_)
            | RibbonAction::PlotToggle3DProjection
            | RibbonAction::PlotToggle3DColorbar
            | RibbonAction::PlotAddTrace
            | RibbonAction::PlotDeleteTrace
            | RibbonAction::PlotSetTraceStyle(_)
            | RibbonAction::PlotSetLineStyle(_)
            | RibbonAction::PlotSetThickness(_)
            | RibbonAction::PlotSetSymbol(_)
            | RibbonAction::PlotSetColor(_)
            | RibbonAction::PlotToggleLogX
            | RibbonAction::PlotToggleLogY
            | RibbonAction::PlotToggleBoxedCrossed
            | RibbonAction::PlotToggleGridlines
            | RibbonAction::PlotAddVerticalMarker
            | RibbonAction::PlotAddHorizontalMarker
            | RibbonAction::PlotClearMarkers
            | RibbonAction::PlotToggleCrosshair
            | RibbonAction::PlotToggleLegend
            | RibbonAction::PlotToggleAxisExpressions => {
                self.apply_plot_ribbon_action(action);
            }
            RibbonAction::ToggleFunctionsBrowser => {
                self.toggle_functions_browser();
            }
            RibbonAction::InsertFunction(name) => {
                self.insert_function_from_browser(name);
            }
            RibbonAction::InsertDataImport(kind) => {
                self.insert_data_import_with_dialog(kind);
            }
            RibbonAction::InsertIncludeWorksheet => {
                self.insert_include_with_dialog();
            }
            RibbonAction::ReloadIncludes => {
                self.reload_includes();
            }
            RibbonAction::InsertInputControl(tool) => {
                self.insert_input_control(tool);
            }
            RibbonAction::InsertIntegral => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertIntegral);
                }
            }
            RibbonAction::InsertDerivative { partial } => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertDerivative { partial });
                }
            }
            RibbonAction::InsertSummation => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertSummation);
                }
            }
            RibbonAction::InsertProduct => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertProduct);
                }
            }
            RibbonAction::InsertLimit => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertLimit);
                }
            }
            RibbonAction::InsertGradient => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertGradient);
                }
            }
            RibbonAction::InsertPostfix(kind) => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertPostfix(kind));
                }
            }
            RibbonAction::InsertInfix(kind) => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertInfix(kind));
                }
            }
            RibbonAction::InsertGlobalDefine => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertGlobalDefine);
                }
            }
            RibbonAction::InsertBoldEqual => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertBoldEqual);
                }
            }
            RibbonAction::ToggleEquationBreak => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::ToggleEquationBreak);
                }
            }
            RibbonAction::InsertSymbolicEval => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertSymbolicEval);
                }
            }
            RibbonAction::InsertProgram => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertProgram);
                }
            }
            RibbonAction::InsertProgramStatement(kind) => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertProgramStatement(kind));
                }
            }
            RibbonAction::AddSymbolicKeyword(name) => {
                if self.ensure_math_editing() {
                    if matches!(
                        self.struct_editor.as_ref().map(|(_, se)| se.stmt()),
                        Some(MathEditStmt::SymbolicEval { .. })
                    ) {
                        self.apply_math_action(MathEditAction::AddSymbolicKeyword(name));
                    } else {
                        self.apply_math_action(MathEditAction::InsertSymbolicEval);
                        self.apply_math_action(MathEditAction::AddSymbolicKeyword(name));
                    }
                }
            }
            RibbonAction::RemoveSymbolicKeyword => {
                self.apply_math_action(MathEditAction::RemoveSymbolicKeyword);
            }
            RibbonAction::ToggleHideSymbolicLhs => {
                self.apply_math_action(MathEditAction::ToggleHideSymbolicLhs);
            }
            RibbonAction::ToggleHideSymbolicKeywords => {
                self.apply_math_action(MathEditAction::ToggleHideSymbolicKeywords);
            }
            RibbonAction::SetLabel(label) => {
                self.active_label = label;
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::SetLabel(label));
                }
            }
            RibbonAction::ResultFormatEdit(edit) => {
                self.apply_result_format_ribbon_edit(edit);
            }
            RibbonAction::MatrixInsertRowAbove => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::MatrixInsertRowAbove);
                }
            }
            RibbonAction::MatrixInsertRowBelow => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::MatrixInsertRowBelow);
                }
            }
            RibbonAction::MatrixInsertColLeft => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::MatrixInsertColLeft);
                }
            }
            RibbonAction::MatrixInsertColRight => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::MatrixInsertColRight);
                }
            }
            RibbonAction::MatrixDeleteRow => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::MatrixDeleteRow);
                }
            }
            RibbonAction::MatrixDeleteCol => {
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::MatrixDeleteCol);
                }
            }
            RibbonAction::MatrixSetSize { rows, cols } => {
                self.matrix_picker_rows = rows.clamp(1, 6);
                self.matrix_picker_cols = cols.clamp(1, 8);
                if self.ensure_math_editing() {
                    self.apply_math_action(MathEditAction::InsertMatrix { rows, cols });
                }
            }
            RibbonAction::InsertMatrixOperator(kind) => {
                if self.ensure_math_editing() {
                    let edit_action = match kind {
                        MatrixOperatorKind::Transpose => {
                            MathEditAction::InsertPostfix(PostfixKind::Transpose)
                        }
                        MatrixOperatorKind::Determinant => {
                            MathEditAction::InsertPostfix(PostfixKind::Determinant)
                        }
                        MatrixOperatorKind::Inverse => {
                            MathEditAction::InsertPostfix(PostfixKind::Inverse)
                        }
                        MatrixOperatorKind::Cross => MathEditAction::InsertInfix(InfixKind::Cross),
                        MatrixOperatorKind::Vectorize => {
                            MathEditAction::InsertPostfix(PostfixKind::Vectorize)
                        }
                        MatrixOperatorKind::MatrixRow => {
                            MathEditAction::InsertInfix(InfixKind::MatrixRow)
                        }
                        MatrixOperatorKind::MatrixColumn => {
                            MathEditAction::InsertInfix(InfixKind::MatrixColumn)
                        }
                        MatrixOperatorKind::VectorSum => {
                            MathEditAction::InsertPostfix(PostfixKind::VectorSum)
                        }
                    };
                    self.apply_math_action(edit_action);
                }
            }
            RibbonAction::InsertConstant(symbol) => {
                self.insert_ribbon_constant(symbol);
            }
        }
    }

    fn ensure_active_math_region(&mut self) -> bool {
        if self.active_math_editing() {
            return true;
        }
        if self.editor.is_editing() {
            return false;
        }
        self.create_region_on_current_page(RegionTool::Math)
            .is_some()
    }

    fn ensure_math_editing(&mut self) -> bool {
        if self.active_math_editing() {
            return true;
        }
        if self.editor.is_editing() {
            return false;
        }
        if let Some(region_id) = self.model.selected_region
            && self
                .document
                .worksheet
                .region(region_id)
                .is_some_and(|region| matches!(region.kind, mathcrab_document::RegionKind::Math(_)))
        {
            return self.start_editing_region(region_id);
        }
        self.create_region_on_current_page(RegionTool::Math)
            .is_some()
    }

    /// Ensure a math region is being edited for a worksheet-level operator
    /// shortcut, creating one at the crosshair/insertion point on a blank
    /// canvas exactly like Mathcad Prime (`Ctrl+M`, `Ctrl+Shift+I`, `]`, `\`).
    fn ensure_math_region_for_shortcut(&mut self) -> bool {
        if self.active_math_editing() {
            return true;
        }
        if self.editor.is_editing() {
            return false;
        }
        if let Some(region_id) = self.model.selected_region
            && self
                .document
                .worksheet
                .region(region_id)
                .is_some_and(|region| matches!(region.kind, mathcrab_document::RegionKind::Math(_)))
        {
            return self.start_editing_region(region_id);
        }
        if self.insertion_point().is_none()
            && let Some((page, local_pos)) = self.last_pointer_doc_point
            && page < self.document.worksheet.pages.len()
        {
            self.insertion = Some(InsertionPoint {
                page,
                pos: snap_to_grid(&self.document.worksheet, page, local_pos),
                parent_area: None,
                parent_band: None,
            });
        }
        self.create_region_on_current_page(RegionTool::Math)
            .is_some()
    }

    /// Mathcad Prime `Ctrl` / `Ctrl+Shift` operator shortcut, as printed in the
    /// tooltips of Prime 12's Operators and Programming galleries.
    ///
    /// `Ctrl+\` is Return inside a program and the nth root elsewhere. Shifted
    /// keys match both the physical key and the character it produces, because
    /// platforms report either one.
    fn prime_math_shortcut(&self, key: egui::Key, shift: bool) -> Option<MathEditAction> {
        use egui::Key;
        let statement = MathEditAction::InsertProgramStatement;
        if shift {
            return Some(match key {
                Key::I => MathEditAction::InsertIntegral,
                Key::D => MathEditAction::InsertDerivative { partial: false },
                Key::S | Key::Num4 => MathEditAction::InsertSummation,
                Key::Num3 => MathEditAction::InsertProduct,
                Key::G => MathEditAction::InsertGradient,
                Key::Backtick => MathEditAction::InsertGlobalDefine,
                Key::T => MathEditAction::InsertPostfix(PostfixKind::Transpose),
                Key::Num6 => MathEditAction::InsertPostfix(PostfixKind::Vectorize),
                Key::C => MathEditAction::InsertInfix(InfixKind::MatrixColumn),
                Key::R => MathEditAction::InsertInfix(InfixKind::MatrixRow),
                Key::Num1 | Key::Exclamationmark => MathEditAction::InsertNot,
                Key::Num2 => MathEditAction::InsertLogical(LogicalOp::Or),
                Key::Num5 => MathEditAction::InsertInfix(InfixKind::Xor),
                Key::Num7 => MathEditAction::InsertLogical(LogicalOp::And),
                Key::Enter => MathEditAction::ToggleEquationBreak,
                Key::Num0 => statement(ProgramStatementKind::AlsoIf),
                Key::Quote => statement(ProgramStatementKind::For),
                Key::CloseBracket | Key::CloseCurlyBracket => statement(ProgramStatementKind::Else),
                Key::OpenBracket | Key::OpenCurlyBracket => statement(ProgramStatementKind::Break),
                Key::Semicolon | Key::Colon => statement(ProgramStatementKind::Continue),
                _ => return None,
            });
        }
        let in_program = self
            .struct_editor
            .as_ref()
            .is_some_and(|(_, se)| self.active_math_editing() && se.cursor_in_program());
        Some(match key {
            Key::Backslash if in_program => statement(ProgramStatementKind::Return),
            Key::Backslash => MathEditAction::NthRoot,
            Key::Period => MathEditAction::InsertSymbolicEval,
            Key::Equals => MathEditAction::InsertBoldEqual,
            Key::Minus => MathEditAction::ToggleSubscript,
            Key::Num8 => MathEditAction::InsertInfix(InfixKind::Cross),
            Key::Num9 => MathEditAction::InsertCompare(CompareOp::Le),
            Key::Num0 => MathEditAction::InsertCompare(CompareOp::Ge),
            Key::Semicolon => statement(ProgramStatementKind::ElseIf),
            Key::CloseBracket => statement(ProgramStatementKind::While),
            Key::OpenBracket => statement(ProgramStatementKind::Try),
            _ => return None,
        })
    }

    fn apply_math_shortcut_on_canvas(&mut self, action: MathEditAction) -> bool {
        if !self.ensure_math_region_for_shortcut() {
            return false;
        }
        self.apply_math_action(action) != MathEditOutcome::NoOp
    }

    fn insert_math_symbol_on_canvas(&mut self, symbol: &str) -> bool {
        if !self.ensure_math_region_for_shortcut() {
            return false;
        }
        self.apply_math_text(symbol);
        true
    }

    fn formatting_target_region(&self) -> Option<u64> {
        self.model.selected_region.filter(|region_id| {
            self.document
                .worksheet
                .region(*region_id)
                .is_some_and(|region| matches!(region.kind, mathcrab_document::RegionKind::Math(_)))
        })
    }

    fn apply_result_format_ribbon_edit(&mut self, edit: ResultFormatEdit) {
        let target = self.formatting_target_region();
        self.flush_editor_journal();
        let before = self.capture_snapshot();
        apply_result_format_edit(&mut self.document.worksheet, target, edit);
        self.finish_structural("format result", before);
    }

    fn insert_ribbon_constant(&mut self, symbol: &str) {
        if self.active_math_editing() {
            self.apply_math_text(symbol);
        } else if self.editor.is_editing() {
            self.editor.insert_text(symbol);
            if self.editor.dirty() {
                self.document.mark_dirty();
            }
        } else if self.ensure_active_math_region() {
            self.apply_math_text(symbol);
        }
    }

    fn insert_ribbon_operator(&mut self, kind: OperatorPaletteKind) {
        if !self.ensure_active_math_region() {
            return;
        }
        match kind {
            OperatorPaletteKind::Define => {
                self.apply_math_action(MathEditAction::InsertChar(':'));
            }
            OperatorPaletteKind::Evaluate => {
                self.apply_math_action(MathEditAction::InsertChar('='));
            }
            OperatorPaletteKind::Fraction => {
                self.apply_math_action(MathEditAction::InsertChar('/'));
            }
            OperatorPaletteKind::Power => {
                self.apply_math_action(MathEditAction::InsertChar('^'));
            }
            OperatorPaletteKind::Sqrt => {
                self.apply_math_action(MathEditAction::InsertChar('\\'));
            }
            OperatorPaletteKind::NthRoot => {
                self.apply_math_action(MathEditAction::NthRoot);
            }
            OperatorPaletteKind::Abs => {
                self.apply_math_action(MathEditAction::InsertChar('|'));
            }
            OperatorPaletteKind::Parens => {
                self.apply_math_action(MathEditAction::InsertChar('('));
            }
            OperatorPaletteKind::Matrix => {
                self.apply_math_action(MathEditAction::InsertMatrix { rows: 2, cols: 2 });
            }
            OperatorPaletteKind::Vector => {
                self.apply_math_action(MathEditAction::InsertVector);
            }
            OperatorPaletteKind::Index => {
                self.apply_math_action(MathEditAction::InsertChar('['));
            }
            OperatorPaletteKind::Range => {
                self.apply_math_action(MathEditAction::InsertRange);
            }
            OperatorPaletteKind::Equal => {
                self.apply_math_action(MathEditAction::InsertCompare(CompareOp::Eq));
            }
            OperatorPaletteKind::NotEqual => {
                self.apply_math_action(MathEditAction::InsertCompare(CompareOp::Ne));
            }
            OperatorPaletteKind::LessEqual => {
                self.apply_math_action(MathEditAction::InsertCompare(CompareOp::Le));
            }
            OperatorPaletteKind::GreaterEqual => {
                self.apply_math_action(MathEditAction::InsertCompare(CompareOp::Ge));
            }
        }
    }

    fn insert_ribbon_greek(&mut self, glyph: char) {
        if self.active_math_editing() {
            self.apply_math_action(MathEditAction::InsertChar(glyph));
        } else if self.editor.is_editing() {
            self.editor.insert_text(&glyph.to_string());
            if self.editor.dirty() {
                self.document.mark_dirty();
            }
        } else if self.ensure_active_math_region() {
            self.apply_math_action(MathEditAction::InsertChar(glyph));
        }
    }

    fn insert_ribbon_unit(&mut self, symbol: &str) {
        if self.active_math_editing() {
            let needs_mul = self.struct_editor.as_ref().is_some_and(|(_, se)| {
                let in_unit_slot = se
                    .cursor()
                    .path
                    .0
                    .first()
                    .is_some_and(|s| matches!(s, PathStep::StmtEvalUnit));
                if in_unit_slot {
                    return false;
                }
                matches!(
                    se.node_at(&se.cursor().path),
                    Some(MathEditNode::Token(t)) if !t.trim().is_empty()
                )
            });
            if needs_mul {
                self.apply_math_action(MathEditAction::InsertChar('*'));
            }
            for ch in symbol.chars() {
                self.apply_math_action(MathEditAction::InsertChar(ch));
            }
        } else if self.editor.is_editing() {
            self.editor.insert_text(symbol);
            if self.editor.dirty() {
                self.document.mark_dirty();
            }
        } else if self.ensure_active_math_region() {
            for ch in symbol.chars() {
                self.apply_math_action(MathEditAction::InsertChar(ch));
            }
        }
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        let preference = match self.preferences.theme {
            ThemePreference::System => egui::ThemePreference::System,
            ThemePreference::Light => egui::ThemePreference::Light,
            ThemePreference::Dark => egui::ThemePreference::Dark,
        };
        ctx.set_theme(preference);
    }

    fn apply_display_preferences(&mut self, ctx: &egui::Context) {
        // Ctrl+=, Ctrl+- and Ctrl+0 are worksheet shortcuts; egui must not
        // also rescale the whole window with them.
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        let theme = self.preferences.theme;
        let reduce_motion = self.preferences.reduce_motion;
        if self.last_applied_theme == Some(theme)
            && self.last_applied_reduce_motion == Some(reduce_motion)
        {
            return;
        }
        self.apply_theme(ctx);
        ctx.all_styles_mut(|style| {
            style.animation_time = if reduce_motion {
                0.0
            } else {
                DEFAULT_ANIMATION_TIME
            };
            style.scroll_animation = if reduce_motion {
                egui::style::ScrollAnimation::none()
            } else {
                egui::style::ScrollAnimation::default()
            };
            let palette = Palette::for_theme(style.visuals.dark_mode);
            style.visuals.widgets.active.bg_stroke = Stroke::new(2.0, palette.focus);
            style.visuals.widgets.active.fg_stroke.width =
                style.visuals.widgets.active.fg_stroke.width.max(1.5);
            style.visuals.selection.stroke = Stroke::new(2.0, palette.focus);
            // Mathcrab look: warm neutral chrome, brand-orange accent, softer corners.
            let visuals = &mut style.visuals;
            visuals.panel_fill = palette.chrome;
            visuals.window_fill = palette.chrome_raised;
            visuals.selection.bg_fill = palette.accent_fill;
            visuals.selection.stroke.color = palette.accent_text;
            visuals.hyperlink_color = palette.accent_text;
            visuals.text_cursor.stroke.color = palette.accent_text;
            visuals.window_corner_radius = egui::CornerRadius::same(12);
            visuals.menu_corner_radius = egui::CornerRadius::same(8);
            for widget in [
                &mut visuals.widgets.noninteractive,
                &mut visuals.widgets.inactive,
                &mut visuals.widgets.hovered,
                &mut visuals.widgets.active,
                &mut visuals.widgets.open,
            ] {
                widget.corner_radius = egui::CornerRadius::same(6);
            }
            // Buttons and menus warm up under the pointer; at rest the chrome
            // stays neutral so the accent keeps meaning "active".
            visuals.widgets.hovered.weak_bg_fill = palette.accent_hover;
            visuals.widgets.hovered.bg_fill = palette.accent_hover;
            visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, palette.accent_line);
            visuals.widgets.active.weak_bg_fill = palette.accent_fill;
            visuals.widgets.active.bg_fill = palette.accent_fill;
            visuals.widgets.open.weak_bg_fill = palette.accent_fill;
            visuals.widgets.open.bg_fill = palette.accent_fill;
            visuals.widgets.open.bg_stroke = Stroke::new(1.0, palette.accent_line);
            style.spacing.button_padding = Vec2::new(6.0, 3.0);
        });
        self.last_applied_theme = Some(theme);
        self.last_applied_reduce_motion = Some(reduce_motion);
    }

    fn process_global_events(&mut self, ctx: &egui::Context) {
        if self.any_dialog_open() {
            let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
            if escape {
                ctx.input_mut(|input| {
                    input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                });
                self.close_dialogs();
            }
            return;
        }
        if self.find_open {
            let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
            if escape {
                ctx.input_mut(|input| {
                    input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
                });
                self.find_open = false;
                self.find_field_focused = false;
                self.find_field_focus = None;
                return;
            }
        }
        let dropped_paths: Vec<PathBuf> = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        });
        for path in dropped_paths {
            self.drop_path(&path);
        }

        let rich_editing = self.active_rich_text_editing();
        let math_editing = self.active_math_editing();
        let editing_region = self.editor.is_editing();
        let plot_field_editing = self.plot_field_edit.is_some();
        let text_input_focused = ctx.text_edit_focused() && !editing_region;
        let events = ctx.input(|input| input.events.clone());
        for event in events {
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            let command = modifiers.command || modifiers.ctrl;
            let shift = modifiers.shift;
            let alt = modifiers.alt;
            if !command && !alt && key == egui::Key::F1 {
                self.open_shortcuts_dialog();
                continue;
            }
            if !command && !alt && !shift && key == egui::Key::F2 {
                self.functions_browser.toggle();
                self.functions_browser_focus_pending = self.functions_browser.is_open();
                continue;
            }
            if !alt && !shift && key == egui::Key::F5 {
                self.force_recalculate();
                continue;
            }
            if !alt && !command && !shift && key == egui::Key::F9 {
                self.force_recalculate();
                continue;
            }
            if !command {
                continue;
            }
            match key {
                egui::Key::O if !shift && !alt => self.open_with_dialog(),
                egui::Key::N if !alt => {
                    if shift {
                        self.new_tab();
                    } else {
                        self.new_blank();
                    }
                }
                egui::Key::W if !alt => {
                    if shift {
                        if !math_editing
                            && !editing_region
                            && !plot_field_editing
                            && !text_input_focused
                        {
                            self.insert_include_with_dialog();
                        }
                    } else if !shift {
                        self.request_close_active_tab();
                    }
                }
                egui::Key::Tab if !alt => {
                    if shift {
                        self.previous_tab();
                    } else {
                        self.next_tab();
                    }
                }
                egui::Key::S if !alt => {
                    if shift {
                        if !math_editing {
                            self.save_as_with_dialog();
                        }
                    } else {
                        self.save();
                    }
                }
                egui::Key::E if alt && !shift => {
                    self.export_pdf_with_dialog(PageSelection::AllPages);
                }
                egui::Key::E
                    if shift
                        && !alt
                        && !rich_editing
                        && !editing_region
                        && !plot_field_editing
                        && !text_input_focused =>
                {
                    self.insert_data_import_with_dialog(DataImportKind::Excel);
                }
                egui::Key::P if shift && !alt && !math_editing => {
                    // Inside math editing Prime uses Ctrl+Shift+P for π; on
                    // the canvas with a live insertion point we let the editor
                    // shortcut create a math region with π instead of hijacking
                    // page setup. With no placement point it stays Page Setup.
                    if !editing_region
                        && !plot_field_editing
                        && !text_input_focused
                        && self.insertion_point().is_none()
                    {
                        self.open_page_setup_dialog();
                    }
                }
                egui::Key::Comma
                    if !shift
                        && !alt
                        && !editing_region
                        && !plot_field_editing
                        && !text_input_focused =>
                {
                    self.open_display_dialog();
                }
                egui::Key::T
                    if !shift
                        && !alt
                        && !editing_region
                        && !plot_field_editing
                        && !text_input_focused =>
                {
                    self.create_region_on_current_page(RegionTool::RichText);
                }
                egui::Key::T
                    if shift
                        && !alt
                        && !math_editing
                        && !editing_region
                        && !plot_field_editing
                        && !text_input_focused =>
                {
                    self.create_text_block_on_current_page();
                }
                egui::Key::M
                    if shift
                        && !alt
                        && !rich_editing
                        && !editing_region
                        && !plot_field_editing
                        && !text_input_focused =>
                {
                    self.create_region_on_current_page(RegionTool::Math);
                }
                egui::Key::F if !shift && !alt => self.open_find_panel(false),
                egui::Key::H if !shift && !alt => self.open_find_panel(true),
                egui::Key::Num2
                    if !shift
                        && !alt
                        && !editing_region
                        && !plot_field_editing
                        && !text_input_focused =>
                {
                    self.create_plot_on_current_page(PlotKind::Xy);
                }
                egui::Key::Num3
                    if !shift
                        && !alt
                        && !editing_region
                        && !plot_field_editing
                        && !text_input_focused =>
                {
                    self.create_plot_on_current_page(PlotKind::Plot3D);
                }
                egui::Key::Num4
                    if !shift
                        && !alt
                        && !editing_region
                        && !plot_field_editing
                        && !text_input_focused =>
                {
                    self.create_plot_on_current_page(PlotKind::Polar);
                }
                egui::Key::Num5
                    if !shift
                        && !alt
                        && !editing_region
                        && !plot_field_editing
                        && !text_input_focused =>
                {
                    self.create_plot_on_current_page(PlotKind::Contour);
                }
                egui::Key::Num6
                    if !shift
                        && !alt
                        && !editing_region
                        && !plot_field_editing
                        && !text_input_focused =>
                {
                    self.insert_input_table();
                }
                egui::Key::Num7
                    if !shift
                        && !alt
                        && !editing_region
                        && !plot_field_editing
                        && !text_input_focused =>
                {
                    self.insert_solve_block();
                }
                egui::Key::A
                    if shift
                        && !alt
                        && !editing_region
                        && !plot_field_editing
                        && !text_input_focused =>
                {
                    self.insert_collapsible_area();
                }
                _ => {}
            }
        }
    }

    fn process_editor_events(&mut self, ctx: &egui::Context) {
        if self.any_dialog_open() {
            return;
        }
        if self.find_open && self.find_field_focused {
            return;
        }
        // Keystrokes belong to a focused text field (function search, a
        // worksheet control), not to the worksheet behind it.
        if ctx.text_edit_focused() {
            return;
        }
        if self.plot_field_edit.is_some() {
            let events = ctx.input(|input| input.events.clone());
            for event in events {
                match event {
                    egui::Event::Text(text) => {
                        if let Some(edit) = self.plot_field_edit.as_mut()
                            && edit.buffer.insert_text(&text)
                        {
                            self.sync_plot_field_edit();
                        }
                    }
                    egui::Event::Paste(text) => {
                        if let Some(edit) = self.plot_field_edit.as_mut()
                            && edit.buffer.paste(&text)
                        {
                            self.sync_plot_field_edit();
                        }
                    }
                    egui::Event::Copy => {
                        if let Some(edit) = self.plot_field_edit.as_ref()
                            && let Some(text) = edit.buffer.copy_selection()
                        {
                            ctx.copy_text(text);
                        }
                    }
                    egui::Event::Cut => {
                        let copied = self
                            .plot_field_edit
                            .as_mut()
                            .and_then(|edit| edit.buffer.cut_selection());
                        if let Some(text) = copied {
                            ctx.copy_text(text);
                            self.sync_plot_field_edit();
                        }
                    }
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => {
                        self.handle_plot_field_key(ctx, key, modifiers);
                    }
                    _ => {}
                }
            }
            return;
        }
        let events = ctx.input(|input| input.events.clone());
        let has_space_key = events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::Space,
                    pressed: true,
                    ..
                }
            )
        });
        for event in events {
            match event {
                egui::Event::Copy => {
                    if self.active_rich_text_editing() {
                        let text = self.editor.active_rich_text_editor().and_then(|editor| {
                            if editor.embedded_edit().is_some() {
                                editor.embedded_selected_source()
                            } else {
                                editor.copy_selection()
                            }
                        });
                        if let Some(text) = text {
                            ctx.copy_text(text);
                        }
                    } else if self.active_math_editing() {
                        if let Some(text) = self.copy_math_selection() {
                            ctx.copy_text(text);
                        }
                    } else if self.editor.is_editing()
                        && let Some(text) = self.editor.copy_selection()
                    {
                        ctx.copy_text(text);
                    } else if !self.editor.is_editing() {
                        self.copy_selected_regions(Some(ctx));
                    }
                }
                egui::Event::Cut => {
                    if self.active_rich_text_editing() {
                        let embedded = self
                            .editor
                            .active_rich_text_editor()
                            .is_some_and(|editor| editor.embedded_edit().is_some());
                        let mut copied = None;
                        self.apply_rich_edit("cut", |editor| {
                            copied = if embedded {
                                editor.cut_embedded_selection()
                            } else {
                                editor.cut_selection()
                            };
                            copied.is_some()
                        });
                        if let Some(text) = copied {
                            ctx.copy_text(text);
                        }
                    } else if self.active_math_editing() {
                        if let Some(text) = self.cut_math_selection() {
                            ctx.copy_text(text);
                        }
                    } else if self.editor.is_editing()
                        && let Some(text) = self.editor.cut_selection()
                    {
                        ctx.copy_text(text);
                    } else if !self.editor.is_editing() {
                        self.cut_selected_regions(Some(ctx));
                    }
                }
                egui::Event::Paste(text) => {
                    if self.active_rich_text_editing() {
                        if self
                            .editor
                            .active_rich_text_editor()
                            .is_some_and(|editor| editor.embedded_edit().is_some())
                        {
                            self.apply_embedded_math_edit_text(&text);
                        } else {
                            self.apply_rich_edit("paste", |editor| editor.paste(&text));
                        }
                    } else if self.active_math_editing() {
                        self.paste_math_text(&text);
                    } else if self.editor.is_editing() {
                        self.editor.paste(&text);
                    } else if !self.region_clipboard.is_empty() {
                        self.paste_region_clipboard();
                    }
                }
                egui::Event::Text(text) => {
                    if self.active_rich_text_editing() {
                        if self
                            .editor
                            .active_rich_text_editor()
                            .is_some_and(|editor| editor.embedded_edit().is_some())
                        {
                            self.apply_embedded_math_edit_text(&text);
                        } else {
                            self.apply_rich_edit("type", |editor| editor.insert_text(&text));
                        }
                    } else if self.active_math_editing() {
                        if text == " " && has_space_key {
                            continue;
                        }
                        self.apply_math_text(&text);
                    } else if self.editor.is_editing() {
                        self.editor.insert_text(&text);
                    } else if !text.trim().is_empty() {
                        let pointer_pressed_this_frame = ctx.input(|input| {
                            input.events.iter().any(|event| {
                                matches!(event, egui::Event::PointerButton { pressed: true, .. })
                            })
                        });
                        if self.focus_is_canvas
                            || self.insertion.is_some()
                            || pointer_pressed_this_frame
                        {
                            self.pending_canvas_text.push_str(&text);
                        }
                    }
                }
                egui::Event::Ime(ime) => {
                    if self.editor.is_editing() {
                        match ime {
                            egui::ImeEvent::Preedit { text, .. } => {
                                self.editor.set_ime_preedit(&text);
                            }
                            egui::ImeEvent::Commit(text) => {
                                if self.active_rich_text_editing() {
                                    self.editor.clear_ime_preedit();
                                    if self
                                        .editor
                                        .active_rich_text_editor()
                                        .is_some_and(|editor| editor.embedded_edit().is_some())
                                    {
                                        self.apply_embedded_math_edit_text(&text);
                                    } else {
                                        self.apply_rich_edit("type", |editor| {
                                            editor.insert_text(&text)
                                        });
                                    }
                                } else if self.active_math_editing() {
                                    self.editor.clear_ime_preedit();
                                    self.apply_math_text(&text);
                                } else {
                                    self.editor.commit_ime(&text);
                                }
                            }
                            egui::ImeEvent::DeleteSurrounding {
                                before_chars,
                                after_chars,
                            } if !self.active_math_editing()
                                && !self.active_rich_text_editing() =>
                            {
                                self.editor
                                    .delete_ime_surrounding(before_chars, after_chars);
                            }
                            _ => {}
                        }
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    self.handle_editor_key(ctx, key, modifiers);
                }
                _ => {}
            }
        }
        if self.editor.dirty() {
            self.document.mark_dirty();
        }
    }

    fn handle_plot_field_key(
        &mut self,
        ctx: &egui::Context,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) {
        let command = modifiers.command || modifiers.ctrl;
        let extend = modifiers.shift;
        if command {
            match key {
                egui::Key::A => {
                    if let Some(edit) = self.plot_field_edit.as_mut() {
                        edit.buffer.select_all();
                    }
                }
                egui::Key::C => {
                    if let Some(edit) = self.plot_field_edit.as_ref()
                        && let Some(text) = edit.buffer.copy_selection()
                    {
                        ctx.copy_text(text);
                    }
                }
                egui::Key::X => {
                    let copied = self
                        .plot_field_edit
                        .as_mut()
                        .and_then(|edit| edit.buffer.cut_selection());
                    if let Some(text) = copied {
                        ctx.copy_text(text);
                        self.sync_plot_field_edit();
                    }
                }
                egui::Key::G => {
                    let mut toggled_changed = false;
                    if let Some(edit) = self.plot_field_edit.as_mut() {
                        let text = edit.buffer.text().to_string();
                        let caret = edit.buffer.caret();
                        if let Some((updated, new_caret)) =
                            crate::greek::toggle_greek_before_caret(&text, caret)
                            && edit.buffer.replace_range(0..text.len(), &updated)
                        {
                            let clamped = new_caret.min(edit.buffer.text().len());
                            edit.buffer.set_caret(clamped);
                            toggled_changed = true;
                        }
                    }
                    if toggled_changed {
                        self.history.break_coalescing();
                        self.sync_plot_field_edit();
                    }
                }
                egui::Key::Z => {
                    self.finish_plot_field_edit();
                    if modifiers.shift {
                        self.perform_redo();
                    } else {
                        self.perform_undo();
                    }
                }
                egui::Key::Y => {
                    self.finish_plot_field_edit();
                    self.perform_redo();
                }
                _ => {}
            }
            return;
        }
        let mut mutated = false;
        let mut finish = false;
        let mut cycle: Option<bool> = None;
        if let Some(edit) = self.plot_field_edit.as_mut() {
            match key {
                egui::Key::Escape | egui::Key::Enter => {
                    finish = true;
                }
                egui::Key::Tab => {
                    ctx.input_mut(|input| {
                        input.consume_key(modifiers, key);
                    });
                    cycle = Some(modifiers.shift);
                }
                egui::Key::Backspace => mutated = edit.buffer.delete_backward(),
                egui::Key::Delete => mutated = edit.buffer.delete_forward(),
                egui::Key::ArrowLeft => mutated = edit.buffer.move_left(extend),
                egui::Key::ArrowRight => mutated = edit.buffer.move_right(extend),
                egui::Key::Home => mutated = edit.buffer.move_home(extend),
                egui::Key::End => mutated = edit.buffer.move_end(extend),
                _ => {}
            }
        }
        if mutated {
            self.history.break_coalescing();
            self.sync_plot_field_edit();
        }
        if let Some(backwards) = cycle {
            let Some(edit) = self.plot_field_edit.as_ref() else {
                return;
            };
            let region_id = edit.region_id;
            let current = edit.field;
            self.finish_plot_field_edit();
            let order = self
                .document
                .worksheet
                .region(region_id)
                .and_then(|region| match &region.kind {
                    mathcrab_document::RegionKind::Plot(plot) => {
                        Some(plot_ui::plot_field_order(plot))
                    }
                    _ => None,
                })
                .unwrap_or_default();
            if order.is_empty() {
                return;
            }
            let index = order
                .iter()
                .position(|field| *field == current)
                .unwrap_or(0);
            let next_index = if backwards {
                (index + order.len() - 1) % order.len()
            } else {
                (index + 1) % order.len()
            };
            let _ = self.begin_plot_field_edit(region_id, order[next_index]);
            return;
        }
        if finish {
            self.finish_plot_field_edit();
        }
    }

    fn handle_editor_key(
        &mut self,
        ctx: &egui::Context,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) {
        if self.any_dialog_open() {
            return;
        }
        let command = modifiers.command || modifiers.ctrl;
        let extend = modifiers.shift;
        if self.active_math_editing() {
            if command {
                if modifiers.shift {
                    match key {
                        egui::Key::Z => {
                            // Mathcad Prime: Ctrl+Shift+Z inserts ∞ in math
                            // editing; redo is Ctrl+Y.
                            self.apply_math_text("∞");
                        }
                        egui::Key::P => {
                            // Prime 12 `EquationCommands.cs`: InsertPi = Ctrl+Shift+P.
                            self.apply_math_text("π");
                        }
                        _ => {
                            if let Some(action) = self.prime_math_shortcut(key, true) {
                                self.apply_math_action(action);
                            }
                        }
                    }
                    return;
                }
                match key {
                    egui::Key::Z => {
                        let can_struct_undo = self
                            .struct_editor
                            .as_ref()
                            .is_some_and(|(_, se)| se.can_undo());
                        if can_struct_undo {
                            self.apply_math_action(MathEditAction::Undo);
                        } else {
                            self.perform_undo();
                        }
                    }
                    egui::Key::Y => {
                        let can_struct_redo = self
                            .struct_editor
                            .as_ref()
                            .is_some_and(|(_, se)| se.can_redo());
                        if can_struct_redo {
                            self.apply_math_action(MathEditAction::Redo);
                        } else {
                            self.perform_redo();
                        }
                    }
                    egui::Key::A => {
                        self.struct_select_all = true;
                        if let Some((_, se)) = &mut self.struct_editor {
                            while se.apply(MathEditAction::ExpandSelection)
                                == MathEditOutcome::Changed
                            {}
                        }
                        self.editor.select_all();
                        self.history.break_coalescing();
                    }
                    egui::Key::C => {
                        if let Some(text) = self.copy_math_selection() {
                            ctx.copy_text(text);
                        }
                    }
                    egui::Key::X => {
                        if let Some(text) = self.cut_math_selection() {
                            ctx.copy_text(text);
                        }
                    }
                    egui::Key::G => {
                        self.apply_math_action(MathEditAction::ToggleGreek);
                    }
                    egui::Key::M => {
                        // Prime 12 Ctrl+M inserts a 1×1 matrix placeholder;
                        // Shift+Space adds a column and Shift+Enter a row.
                        self.apply_math_action(MathEditAction::InsertMatrix { rows: 1, cols: 1 });
                    }
                    _ => {
                        if let Some(action) = self.prime_math_shortcut(key, false) {
                            self.apply_math_action(action);
                        }
                    }
                }
                return;
            }
            if modifiers.alt {
                let template = match key {
                    egui::Key::Num1 => Some(Template::Fraction),
                    egui::Key::Num2 => Some(Template::Power),
                    egui::Key::Num3 => Some(Template::Sqrt),
                    egui::Key::Num4 => Some(Template::Parentheses),
                    _ => None,
                };
                if let Some(template) = template {
                    self.perform_template(template);
                }
                return;
            }
            match key {
                egui::Key::Escape => {
                    let region = self.editor.active_region();
                    self.finish_editing();
                    self.pending_region_focus = region;
                }
                egui::Key::Enter => {
                    if modifiers.shift {
                        if self
                            .struct_editor
                            .as_ref()
                            .is_some_and(|(_, se)| se.cursor_in_program())
                        {
                            self.apply_math_action(MathEditAction::ProgramExitBody);
                        } else {
                            self.apply_math_action(MathEditAction::MatrixAddRow);
                        }
                    } else {
                        self.apply_math_action(MathEditAction::Commit);
                    }
                }
                egui::Key::Tab => {
                    ctx.input_mut(|input| {
                        input.consume_key(modifiers, egui::Key::Tab);
                    });
                    if modifiers.shift {
                        self.apply_math_action(MathEditAction::PrevSlot);
                    } else {
                        self.apply_math_action(MathEditAction::NextSlot);
                    }
                }
                egui::Key::Space => {
                    if modifiers.shift {
                        let in_matrix = self.struct_editor.as_ref().is_some_and(|(_, se)| {
                            se.cursor()
                                .path
                                .0
                                .iter()
                                .any(|step| matches!(step, PathStep::MatrixCell { .. }))
                        });
                        if in_matrix {
                            self.apply_math_action(MathEditAction::MatrixAddCol);
                        } else {
                            self.apply_math_action(MathEditAction::ShrinkSelection);
                        }
                    } else {
                        self.apply_math_action(MathEditAction::InsertChar(' '));
                    }
                }
                egui::Key::ArrowLeft => {
                    self.apply_math_action(MathEditAction::MoveLeft);
                }
                egui::Key::ArrowRight => {
                    self.apply_math_action(MathEditAction::MoveRight);
                }
                egui::Key::ArrowUp => {
                    self.apply_math_action(MathEditAction::MoveUp);
                }
                egui::Key::ArrowDown => {
                    self.apply_math_action(MathEditAction::MoveDown);
                }
                egui::Key::Backspace => {
                    self.apply_math_action(MathEditAction::Backspace);
                }
                egui::Key::Delete => {
                    self.apply_math_action(MathEditAction::Delete);
                }
                _ => {}
            }
            return;
        }
        if self.active_rich_text_editing() {
            let embedded_editing = self
                .editor
                .active_rich_text_editor()
                .is_some_and(|editor| editor.embedded_edit().is_some());
            if command {
                match key {
                    egui::Key::Z => {
                        if modifiers.shift {
                            self.perform_redo();
                        } else {
                            self.perform_undo();
                        }
                    }
                    egui::Key::Y => {
                        self.perform_redo();
                    }
                    egui::Key::A => {
                        if embedded_editing {
                            if let Some(editor) = self.editor.active_rich_text_editor_mut() {
                                editor.select_all_embedded_edit();
                            }
                        } else if let Some(editor) = self.editor.active_rich_text_editor_mut() {
                            editor.select_all();
                        }
                        self.history.break_coalescing();
                    }
                    egui::Key::C => {
                        let text = self.editor.active_rich_text_editor().and_then(|editor| {
                            if editor.embedded_edit().is_some() {
                                editor.embedded_selected_source()
                            } else {
                                editor.copy_selection()
                            }
                        });
                        if let Some(text) = text {
                            ctx.copy_text(text);
                        }
                    }
                    egui::Key::X => {
                        let mut copied = None;
                        self.apply_rich_edit("cut", |editor| {
                            copied = if editor.embedded_edit().is_some() {
                                editor.cut_embedded_selection()
                            } else {
                                editor.cut_selection()
                            };
                            copied.is_some()
                        });
                        if let Some(text) = copied {
                            ctx.copy_text(text);
                        }
                    }
                    egui::Key::B if !modifiers.shift && !embedded_editing => {
                        self.apply_text_format_action(TextFormatAction::ToggleBold);
                    }
                    egui::Key::I if !modifiers.shift && !embedded_editing => {
                        self.apply_text_format_action(TextFormatAction::ToggleItalic);
                    }
                    egui::Key::U if !modifiers.shift && !embedded_editing => {
                        self.apply_text_format_action(TextFormatAction::ToggleUnderline);
                    }
                    egui::Key::K if !modifiers.shift => {
                        self.open_hyperlink_dialog();
                    }
                    egui::Key::Minus if !modifiers.shift && !embedded_editing => {
                        self.apply_text_format_action(TextFormatAction::ToggleSubscript);
                    }
                    egui::Key::M if modifiers.shift && !embedded_editing => {
                        self.insert_rich_embedded_math();
                    }
                    egui::Key::G if embedded_editing => {
                        self.apply_embedded_math_edit_action(MathEditAction::ToggleGreek);
                    }
                    egui::Key::Home => {
                        if embedded_editing {
                            self.mutate_active_rich_editor(|editor| {
                                editor.set_embedded_edit_caret(0)
                            });
                        } else if let Some(editor) = self.editor.active_rich_text_editor_mut() {
                            editor.move_document_start(extend);
                        }
                        self.history.break_coalescing();
                    }
                    egui::Key::End => {
                        if embedded_editing {
                            self.mutate_active_rich_editor(|editor| {
                                let len =
                                    editor.embedded_edit().map_or(0, |edit| edit.source().len());
                                editor.set_embedded_edit_caret(len)
                            });
                        } else if let Some(editor) = self.editor.active_rich_text_editor_mut() {
                            editor.move_document_end(extend);
                        }
                        self.history.break_coalescing();
                    }
                    _ => {}
                }
                return;
            }
            if modifiers.alt {
                return;
            }
            if embedded_editing {
                match key {
                    egui::Key::Escape | egui::Key::Enter => {
                        self.commit_active_embedded_edit();
                        self.history.break_coalescing();
                    }
                    egui::Key::Tab => {
                        ctx.input_mut(|input| {
                            input.consume_key(modifiers, egui::Key::Tab);
                        });
                        self.commit_active_embedded_edit();
                        self.history.break_coalescing();
                    }
                    egui::Key::ArrowLeft => {
                        self.mutate_active_rich_editor(|editor| {
                            editor.move_embedded_edit_left(extend)
                        });
                    }
                    egui::Key::ArrowRight => {
                        self.mutate_active_rich_editor(|editor| {
                            editor.move_embedded_edit_right(extend)
                        });
                    }
                    egui::Key::Backspace => {
                        self.apply_embedded_math_edit_action(MathEditAction::Backspace);
                    }
                    egui::Key::Delete => {
                        self.apply_embedded_math_edit_action(MathEditAction::Delete);
                    }
                    _ => {}
                }
                return;
            }
            match key {
                egui::Key::Escape => {
                    let region = self.editor.active_region();
                    self.finish_editing();
                    self.pending_region_focus = region;
                }
                egui::Key::ArrowLeft => {
                    if let Some(editor) = self.editor.active_rich_text_editor_mut() {
                        editor.move_left(extend);
                    }
                    self.history.break_coalescing();
                }
                egui::Key::ArrowRight => {
                    if let Some(editor) = self.editor.active_rich_text_editor_mut() {
                        editor.move_right(extend);
                    }
                    self.history.break_coalescing();
                }
                egui::Key::ArrowUp => {
                    if let Some(editor) = self.editor.active_rich_text_editor_mut() {
                        editor.move_up(extend);
                    }
                    self.history.break_coalescing();
                }
                egui::Key::ArrowDown => {
                    if let Some(editor) = self.editor.active_rich_text_editor_mut() {
                        editor.move_down(extend);
                    }
                    self.history.break_coalescing();
                }
                egui::Key::Home => {
                    if let Some(editor) = self.editor.active_rich_text_editor_mut() {
                        editor.move_home(extend);
                    }
                    self.history.break_coalescing();
                }
                egui::Key::End => {
                    if let Some(editor) = self.editor.active_rich_text_editor_mut() {
                        editor.move_end(extend);
                    }
                    self.history.break_coalescing();
                }
                egui::Key::Backspace => {
                    self.apply_rich_edit("backspace", |editor| editor.backspace());
                }
                egui::Key::Delete => {
                    self.apply_rich_edit("delete", |editor| editor.delete());
                }
                egui::Key::Enter => {
                    let enter_embedded =
                        self.editor.active_rich_text_editor().is_some_and(|editor| {
                            editor
                                .embedded_math_id_at(editor.selection().focus)
                                .is_some()
                        });
                    if enter_embedded {
                        let mut entered = false;
                        if let Some(editor) = self.editor.active_rich_text_editor_mut() {
                            entered = editor.enter_embedded_math_at_caret();
                        }
                        let _ = entered;
                    } else {
                        self.apply_rich_edit("newline", |editor| editor.insert_newline());
                    }
                }
                _ => {}
            }
            return;
        }
        if self.editor.is_editing() {
            if command {
                match key {
                    egui::Key::Z => {
                        if modifiers.shift {
                            self.perform_redo();
                        } else {
                            self.perform_undo();
                        }
                    }
                    egui::Key::Y => {
                        self.perform_redo();
                    }
                    egui::Key::A => {
                        self.editor.select_all();
                        self.history.break_coalescing();
                    }
                    egui::Key::C => {
                        if let Some(text) = self.editor.copy_selection() {
                            ctx.copy_text(text);
                        }
                    }
                    egui::Key::X => {
                        if let Some(text) = self.editor.cut_selection() {
                            ctx.copy_text(text);
                        }
                    }
                    egui::Key::Home => {
                        self.editor.move_document_start(extend);
                        self.history.break_coalescing();
                    }
                    egui::Key::End => {
                        self.editor.move_document_end(extend);
                        self.history.break_coalescing();
                    }
                    _ => {}
                }
                return;
            }
            if modifiers.alt {
                let template = match key {
                    egui::Key::Num1 => Some(Template::Fraction),
                    egui::Key::Num2 => Some(Template::Power),
                    egui::Key::Num3 => Some(Template::Sqrt),
                    egui::Key::Num4 => Some(Template::Parentheses),
                    _ => None,
                };
                if let Some(template) = template {
                    self.perform_template(template);
                }
                return;
            }
            match key {
                egui::Key::Escape => {
                    let region = self.editor.active_region();
                    self.finish_editing();
                    self.pending_region_focus = region;
                }
                egui::Key::ArrowLeft => {
                    self.editor.move_left(extend);
                    self.history.break_coalescing();
                }
                egui::Key::ArrowRight => {
                    self.editor.move_right(extend);
                    self.history.break_coalescing();
                }
                egui::Key::ArrowUp => {
                    self.editor.move_up(extend);
                    self.history.break_coalescing();
                }
                egui::Key::ArrowDown => {
                    self.editor.move_down(extend);
                    self.history.break_coalescing();
                }
                egui::Key::Home => {
                    self.editor.move_home(extend);
                    self.history.break_coalescing();
                }
                egui::Key::End => {
                    self.editor.move_end(extend);
                    self.history.break_coalescing();
                }
                egui::Key::Backspace => {
                    self.editor.backspace();
                }
                egui::Key::Delete => {
                    self.editor.delete();
                }
                egui::Key::Enter => {
                    self.editor.insert_newline();
                }
                _ => {}
            }
            return;
        }

        if command {
            if modifiers.shift {
                match key {
                    egui::Key::P if self.insertion_point().is_some() => {
                        self.insert_math_symbol_on_canvas("π");
                    }
                    egui::Key::Z if self.insertion_point().is_some() => {
                        self.insert_math_symbol_on_canvas("∞");
                    }
                    egui::Key::Z => {
                        self.perform_redo();
                    }
                    // Global handlers own these on the canvas.
                    egui::Key::T | egui::Key::S | egui::Key::Enter => {}
                    _ => {
                        if let Some(action) = self.prime_math_shortcut(key, true) {
                            self.apply_math_shortcut_on_canvas(action);
                        }
                    }
                }
                return;
            }
            match key {
                egui::Key::Z => {
                    self.perform_undo();
                }
                egui::Key::Y => {
                    self.perform_redo();
                }
                egui::Key::D => {
                    self.duplicate_selected_region();
                }
                egui::Key::A => {
                    self.select_all_regions();
                }
                egui::Key::C => {
                    self.copy_selected_regions(Some(ctx));
                }
                egui::Key::X => {
                    self.cut_selected_regions(Some(ctx));
                }
                egui::Key::V => {
                    if !self.region_clipboard.is_empty() {
                        self.paste_region_clipboard();
                    }
                }
                egui::Key::M => {
                    self.apply_math_shortcut_on_canvas(MathEditAction::InsertMatrix {
                        rows: 1,
                        cols: 1,
                    });
                }
                // Zoom keys unless an insertion point is waiting for math.
                egui::Key::Minus | egui::Key::Num0 | egui::Key::Equals
                    if self.insertion_point().is_none() => {}
                egui::Key::Minus => {}
                _ => {
                    if let Some(action) = self.prime_math_shortcut(key, false) {
                        self.apply_math_shortcut_on_canvas(action);
                    }
                }
            }
            return;
        }
        if modifiers.alt {
            return;
        }
        // Placement mode is completed from the keyboard with Enter (consumed
        // before egui activates the still-focused toolbar button again).
        if self.placement.is_some() && key == egui::Key::Enter && !modifiers.shift {
            ctx.input_mut(|input| {
                input.consume_key(modifiers, key);
            });
            if let Some(tool) = self.placement {
                self.create_region_on_current_page(tool);
            }
            return;
        }
        if self.placement.is_some() && key == egui::Key::Escape && !modifiers.shift {
            ctx.input_mut(|input| {
                input.consume_key(modifiers, key);
            });
            self.placement = None;
            return;
        }
        if !modifiers.shift && key == egui::Key::PageUp {
            self.prev_page();
            return;
        }
        if !modifiers.shift && key == egui::Key::PageDown {
            self.next_page();
            return;
        }
        // Toolbar/dialog widgets own Enter/Space/arrows while they have focus;
        // canvas and region nodes (or no focus) drive region navigation.
        if !self.focus_is_canvas {
            return;
        }
        if key == egui::Key::Tab
            && !modifiers.command
            && !modifiers.ctrl
            && !modifiers.alt
            && let Some(region_id) = self.model.selected_region
            && let Some(region) = self.document.worksheet.region(region_id)
            && let mathcrab_document::RegionKind::Plot(plot) = &region.kind
        {
            let order = plot_ui::plot_field_order(plot);
            if !order.is_empty() {
                ctx.input_mut(|input| {
                    input.consume_key(modifiers, egui::Key::Tab);
                });
                let field = if modifiers.shift {
                    order[order.len() - 1]
                } else {
                    order[0]
                };
                let _ = self.begin_plot_field_edit(region_id, field);
                return;
            }
        }
        if modifiers.shift {
            match key {
                egui::Key::ArrowLeft => {
                    self.resize_selected_by(-RESIZE_STEP_PT, 0.0);
                }
                egui::Key::ArrowRight => {
                    self.resize_selected_by(RESIZE_STEP_PT, 0.0);
                }
                egui::Key::ArrowUp => {
                    self.resize_selected_by(0.0, -RESIZE_STEP_PT);
                }
                egui::Key::ArrowDown => {
                    self.resize_selected_by(0.0, RESIZE_STEP_PT);
                }
                _ => {}
            }
            return;
        }
        match key {
            egui::Key::Delete | egui::Key::Backspace => {
                self.delete_selected_region();
            }
            egui::Key::ArrowLeft => {
                self.move_selected_by(-MOVE_STEP_PT, 0.0);
            }
            egui::Key::ArrowRight => {
                self.move_selected_by(MOVE_STEP_PT, 0.0);
            }
            egui::Key::ArrowUp => {
                self.move_selected_by(0.0, -MOVE_STEP_PT);
            }
            egui::Key::ArrowDown => {
                self.move_selected_by(0.0, MOVE_STEP_PT);
            }
            egui::Key::Escape => {
                if self.placement.is_some() {
                    self.placement = None;
                } else if self.insertion_point().is_some() {
                    self.insertion = None;
                } else {
                    self.model.clear_selection();
                }
            }
            egui::Key::Enter if self.insertion_point().is_some() => {
                self.create_region_on_current_page(RegionTool::Math);
            }
            egui::Key::Enter => {
                self.start_editing_selected();
            }
            _ => {}
        }
    }

    fn show_functions_browser_panel(&mut self, ui: &mut egui::Ui, actions: &mut Vec<RibbonAction>) {
        ui.horizontal(|ui| {
            ui.heading("All Functions");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("Close")
                    .on_hover_text("Close the All Functions side panel")
                    .clicked()
                {
                    self.functions_browser.close();
                }
            });
        });
        ui.label("Search the built-in function library and insert a template into the active math region.");
        ui.separator();
        let mut query = self.functions_browser.query().to_string();
        let search = ui
            .add(
                egui::TextEdit::singleline(&mut query)
                    .hint_text("Search name, signature, description, category…")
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
        let current_group = self.functions_browser.group();
        let combo = egui::ComboBox::from_id_salt("functions-browser-category-filter")
            .selected_text(current_group.map_or("All categories", |group| group.label()))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(current_group.is_none(), "All categories")
                    .clicked()
                {
                    self.functions_browser.set_group(None);
                }
                for &group in FunctionBrowserGroup::ALL {
                    if ui
                        .selectable_label(current_group == Some(group), group.label())
                        .clicked()
                    {
                        self.functions_browser.set_group(Some(group));
                    }
                }
            });
        combo.response.accessible_name("Function category filter");
        let results = self.functions_browser.results();
        ui.horizontal(|ui| {
            ui.label(format!("{} function(s)", results.len()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("Clear")
                    .on_hover_text("Clear search query and category filter")
                    .clicked()
                {
                    self.functions_browser.set_query("");
                    self.functions_browser.set_group(None);
                }
            });
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for doc in &results {
                    let doc = *doc;
                    ui.push_id(doc.name, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                let title = ui
                                    .add(
                                        egui::Label::new(egui::RichText::new(doc.name).strong())
                                            .sense(egui::Sense::click()),
                                    )
                                    .on_hover_text(format!(
                                        "{} — {}\nDouble-click or press Insert",
                                        doc.signature,
                                        doc.category.as_str()
                                    ));
                                if title.double_clicked() {
                                    actions.push(RibbonAction::InsertFunction(doc.name));
                                }
                                ui.label(egui::RichText::new(doc.signature).small().monospace());
                                ui.label(
                                    egui::RichText::new(doc.summary)
                                        .small()
                                        .color(ui.visuals().weak_text_color()),
                                );
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                if ui
                                    .small_button("Insert")
                                    .on_hover_text(format!(
                                        "Insert {} into the active math region",
                                        functions_browser::insertion_text(doc)
                                    ))
                                    .clicked()
                                {
                                    actions.push(RibbonAction::InsertFunction(doc.name));
                                }
                                ui.label(
                                    egui::RichText::new(doc.category.as_str())
                                        .small()
                                        .color(ui.visuals().weak_text_color()),
                                );
                            });
                        });
                    });
                    ui.separator();
                }
                if results.is_empty() {
                    ui.label("No functions match the current search and category filter.");
                }
            });
    }

    fn show_dialogs(&mut self, ctx: &egui::Context) {
        self.show_find_panel(ctx);
        self.show_hyperlink_dialog(ctx);
        self.show_page_setup_dialog(ctx);
        self.show_display_dialog(ctx);
        self.show_shortcuts_dialog(ctx);
        self.show_about_dialog(ctx);
        self.show_header_footer_editor_dialog(ctx);
        self.show_table_editor_dialog(ctx);
        self.show_close_tab_dialog(ctx);
    }

    fn show_header_footer_editor_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.header_footer_editor.take() else {
            return;
        };
        let mut commit = false;
        let mut cancel = false;
        let band = editor.band;
        egui::Modal::new(egui::Id::unique("mathcrab-header-footer-dialog")).show(ctx, |ui| {
            ui.set_min_width(460.0);
            ui.heading(match band {
                HeaderFooterBand::Header => "Edit header",
                HeaderFooterBand::Footer => "Edit footer",
            });
            ui.label(
                "Dynamic fields expand on each page: PageNumber, TotalPages, FileName, FilePath, SavedDate.",
            );
            ui.separator();
            let mut remove_index: Option<usize> = None;
            for (index, item) in editor.draft.iter_mut().enumerate() {
                ui.horizontal(|ui| match item {
                    HeaderFooterItem::Text(text) => {
                        ui.label("Text");
                        ui.text_edit_singleline(text);
                    }
                    HeaderFooterItem::Field(field) => {
                        ui.label(format!(
                            "[{}]",
                            page_presentation::header_footer_field_label(*field)
                        ));
                    }
                    HeaderFooterItem::Math(statement) => {
                        ui.label(format!("[Math] {}", mathcrab_render::to_text(statement)));
                    }
                    HeaderFooterItem::Image(_) => {
                        ui.label("[Image]");
                    }
                });
                if ui.small_button("Remove").clicked() {
                    remove_index = Some(index);
                }
            }
            if let Some(index) = remove_index {
                editor.remove_item(index);
            }
            ui.separator();
            ui.label("Insert field:");
            ui.horizontal_wrapped(|ui| {
                for field in page_presentation::HEADER_FOOTER_FIELDS {
                    if ui
                        .button(page_presentation::header_footer_field_label(field))
                        .clicked()
                    {
                        editor.insert_field(field);
                    }
                }
            });
            if ui.button("Add text").clicked() {
                editor.insert_text("");
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .button("Done")
                    .on_hover_text("Apply header/footer edits")
                    .clicked()
                {
                    commit = true;
                }
                if ui
                    .button("Cancel")
                    .on_hover_text("Discard header/footer edits (Esc)")
                    .clicked()
                {
                    cancel = true;
                }
            });
        });
        if commit {
            self.header_footer_editor = Some(editor);
            self.commit_header_footer_edit();
        } else if cancel {
            self.header_footer_before = None;
        } else {
            self.header_footer_editor = Some(editor);
        }
    }

    fn show_table_editor_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.table_editor.take() else {
            return;
        };
        let mut apply = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("mathcrab-table-editor-dialog")).show(ctx, |ui| {
            ui.set_min_width(420.0);
            ui.heading(format!("Edit input table {}", editor.region_id));
            ui.label(
                "Column headers define column vectors in reading order; units apply to each value.",
            );
            ui.separator();
            egui::Grid::new("mathcrab-table-editor-grid")
                .striped(true)
                .show(ui, |ui| {
                    ui.label("Header");
                    for (col, column) in editor.draft.columns.iter_mut().enumerate() {
                        ui.text_edit_singleline(&mut column.name)
                            .on_hover_text(format!("Column {} name", col + 1));
                    }
                    ui.end_row();
                    ui.label("Unit");
                    for (col, column) in editor.draft.columns.iter_mut().enumerate() {
                        let mut unit = column.unit.clone().unwrap_or_default();
                        if ui
                            .text_edit_singleline(&mut unit)
                            .on_hover_text(format!("Column {} unit", col + 1))
                            .changed()
                        {
                            column.unit = if unit.trim().is_empty() {
                                None
                            } else {
                                Some(unit.trim().to_string())
                            };
                        }
                    }
                    ui.end_row();
                    for (row_index, row) in editor.draft.rows.iter_mut().enumerate() {
                        ui.label(format!("Row {}", row_index + 1));
                        for value in row.iter_mut() {
                            ui.add(egui::DragValue::new(value).speed(1.0));
                        }
                        ui.end_row();
                    }
                });
            ui.horizontal_wrapped(|ui| {
                if ui.button("Add Row").clicked() {
                    let columns = editor.draft.columns.len();
                    editor.draft.rows.push(vec![0.0; columns]);
                }
                if ui.button("Add Column").clicked() {
                    let existing: Vec<&str> = editor
                        .draft
                        .columns
                        .iter()
                        .map(|column| column.name.as_str())
                        .collect();
                    let mut index = editor.draft.columns.len() + 1;
                    let name = loop {
                        let candidate = format!("c{index}");
                        if !existing.contains(&candidate.as_str()) {
                            break candidate;
                        }
                        index += 1;
                    };
                    editor
                        .draft
                        .columns
                        .push(mathcrab_document::TableColumn { name, unit: None });
                    for row in &mut editor.draft.rows {
                        row.push(0.0);
                    }
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Apply").clicked() {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if cancel {
            let _ = self.cancel_table_editor();
        } else if apply {
            self.table_editor = Some(editor);
            self.apply_table_editor();
        } else {
            self.table_editor = Some(editor);
        }
    }

    fn show_close_tab_dialog(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.workspace.pending_close().cloned() else {
            return;
        };
        let mut save = false;
        let mut discard = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("mathcrab-close-tab-dialog")).show(ctx, |ui| {
            ui.set_min_width(360.0);
            ui.heading("Unsaved changes");
            ui.label(format!(
                "Save changes to \"{}\" before closing?",
                pending.title
            ));
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    save = true;
                }
                if ui.button("Don't Save").clicked() {
                    discard = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if save {
            self.confirm_close_pending_save();
        } else if discard {
            self.confirm_close_pending_discard();
        } else if cancel {
            self.cancel_close_pending();
        }
    }

    fn show_page_setup_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.page_setup_dialog else {
            return;
        };
        let mut apply = false;
        let mut apply_document = false;
        let mut reset_defaults = false;
        let mut cancel = false;
        let focus_pending = self.dialog_focus_pending;
        egui::Modal::new(egui::Id::unique("mathcrab-page-setup-dialog")).show(ctx, |ui| {
            ui.set_min_width(380.0);
            ui.heading("Page setup");
            ui.label("Page size");
            ui.horizontal(|ui| {
                let letter = ui.radio_value(&mut draft.size, PageSize::Letter, "Letter");
                if focus_pending {
                    letter.request_focus();
                }
                ui.radio_value(&mut draft.size, PageSize::A4, "A4");
            });
            ui.label("Orientation");
            ui.horizontal(|ui| {
                ui.radio_value(&mut draft.orientation, PageOrientation::Portrait, "Portrait");
                ui.radio_value(
                    &mut draft.orientation,
                    PageOrientation::Landscape,
                    "Landscape",
                );
            });
            ui.separator();
            ui.label("Margins (points)");
            ui.add(
                egui::Slider::new(&mut draft.margins.top, 0.0..=MAX_MARGIN_PT)
                    .text("Top margin (pt)"),
            )
            .on_hover_text("Distance from the top page edge to the content area");
            ui.add(
                egui::Slider::new(&mut draft.margins.right, 0.0..=MAX_MARGIN_PT)
                    .text("Right margin (pt)"),
            )
            .on_hover_text("Distance from the right page edge to the content area");
            ui.add(
                egui::Slider::new(&mut draft.margins.bottom, 0.0..=MAX_MARGIN_PT)
                    .text("Bottom margin (pt)"),
            )
            .on_hover_text("Distance from the bottom page edge to the content area");
            ui.add(
                egui::Slider::new(&mut draft.margins.left, 0.0..=MAX_MARGIN_PT)
                    .text("Left margin (pt)"),
            )
            .on_hover_text("Distance from the left page edge to the content area");
            let sanitized = draft.sanitized();
            let content = sanitized.content_rect_pt();
            ui.label(format!(
                "Preview: {} · content {:.0} × {:.0} pt at ({:.0}, {:.0})",
                sanitized.summary(),
                content.width,
                content.height,
                content.x,
                content.y
            ));
            ui.label("Existing document pages are not changed unless you apply them below; the setup always drives PDF export.");
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("Apply")
                    .on_hover_text("Save page setup preferences and apply them to new, blank and future pages")
                    .clicked()
                {
                    apply = true;
                }
                if ui
                    .button("Apply to document pages")
                    .on_hover_text("Also rewrite every page of the current document; recorded as one undo step")
                    .clicked()
                {
                    apply_document = true;
                }
                if ui
                    .button("Reset defaults")
                    .on_hover_text("Restore Letter, Portrait and 72 pt margins in the dialog")
                    .clicked()
                {
                    reset_defaults = true;
                }
                if ui
                    .button("Cancel")
                    .on_hover_text("Close without applying changes (Esc)")
                    .clicked()
                {
                    cancel = true;
                }
            });
        });
        if reset_defaults {
            draft = PageSetup::default();
        }
        if cancel {
            self.close_dialogs();
            return;
        }
        if apply || apply_document {
            let _ = self.update_page_setup(draft, apply_document);
            self.close_dialogs();
            return;
        }
        self.page_setup_dialog = Some(draft);
        self.dialog_focus_pending = false;
    }

    fn show_display_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.display_dialog else {
            return;
        };
        let mut apply = false;
        let mut cancel = false;
        let focus_pending = self.dialog_focus_pending;
        egui::Modal::new(egui::Id::unique("mathcrab-display-dialog")).show(ctx, |ui| {
            ui.set_min_width(320.0);
            ui.heading("Display preferences");
            ui.label("Theme");
            let system = ui.radio_value(&mut draft.theme, ThemePreference::System, "System");
            if focus_pending {
                system.request_focus();
            }
            ui.radio_value(&mut draft.theme, ThemePreference::Light, "Light");
            ui.radio_value(&mut draft.theme, ThemePreference::Dark, "Dark");
            ui.separator();
            ui.checkbox(&mut draft.reduce_motion, "Reduce motion")
                .on_hover_text("Disable non-essential animation and smooth scrolling");
            ui.label(
                "Reduce motion turns off transition and scroll animations for a calmer display.",
            );
            ui.separator();
            ui.checkbox(&mut draft.show_grid, "Show page grid")
                .on_hover_text("Draw the layout grid on worksheet pages (never printed)");
            ui.horizontal(|ui| {
                if ui
                    .button("Apply")
                    .on_hover_text("Save the display preferences and apply them now")
                    .clicked()
                {
                    apply = true;
                }
                if ui
                    .button("Cancel")
                    .on_hover_text("Close without applying changes (Esc)")
                    .clicked()
                {
                    cancel = true;
                }
            });
        });
        if cancel {
            self.close_dialogs();
            return;
        }
        if apply {
            self.preferences.theme = draft.theme;
            self.preferences.reduce_motion = draft.reduce_motion;
            self.preferences.show_grid = draft.show_grid;
            self.persist_preferences();
            self.apply_theme(ctx);
            self.apply_display_preferences(ctx);
            self.close_dialogs();
            return;
        }
        self.display_dialog = Some(draft);
        self.dialog_focus_pending = false;
    }

    fn show_shortcuts_dialog(&mut self, ctx: &egui::Context) {
        if !self.shortcuts_dialog_open {
            return;
        }
        let mut close = false;
        let focus_pending = self.dialog_focus_pending;
        egui::Modal::new(egui::Id::unique("mathcrab-shortcuts-dialog")).show(ctx, |ui| {
            ui.set_min_width(520.0);
            ui.heading("Keyboard shortcuts");
            ui.label("Ctrl means Control on Linux/Windows and Cmd on macOS.");
            ui.separator();
            for line in [
                "File: Ctrl/Cmd+N new · Ctrl/Cmd+Shift+N new tab · Ctrl/Cmd+O open · Ctrl/Cmd+S save · Shift+Ctrl/Cmd+S save as",
                "Export: Ctrl/Cmd+Alt+E export all pages · PDF menu: current page, print/open",
                "Settings: Ctrl/Cmd+Shift+P page setup (outside math edit) · Ctrl/Cmd+, display preferences · F1 shortcuts · F5/F9 recalculate",
                "Create: click page and type (\" for text) · Ctrl+Shift+M math · Ctrl+T text box · Ctrl+Shift+T text block · Ctrl+6 input table · Ctrl+7 solve block · Ctrl+Shift+A area · Ctrl+W close tab",
                "Rich text: Ctrl+B bold · Ctrl+I italic · Ctrl+U underline · Ctrl+K hyperlink · Ctrl+Shift+M inline math · Ctrl+F find · Ctrl+H replace",
                "Math edit: : define (:=) · = evaluate · / fraction · ^ power · \\ sqrt · Ctrl+\\ nth root · Ctrl+Minus subscript · [ index · | abs · ( parens",
                "Math advanced: Ctrl+G Latin↔Greek · Ctrl+M 1×1 matrix · Shift+Space add col / shrink sel · Shift+Enter add row · Ctrl+Shift+P π · Ctrl+Shift+Z ∞",
                "Calculus: Ctrl+Shift+I integral · Ctrl+Shift+D derivative · Ctrl+Shift+4 summation · Ctrl+Shift+3 product · Ctrl+Shift+P π · Ctrl+Shift+Z ∞",
                "Programming: ] program block · Enter adds step · { local assign ← · } if · Ctrl+; else if · Ctrl+Shift+) also if · Ctrl+Shift+} else · Ctrl+Shift+\" for · Ctrl+] while · Ctrl+\\ return · Ctrl+Shift+{ break · Ctrl+Shift+: continue · Ctrl+[ try",
                "Comparisons & logic: < > strict · <= or Ctrl+9 ≤ · >= or Ctrl+0 ≥ · <> ≠ · Ctrl+Shift+& and · Ctrl+Shift+@ or · Ctrl+Shift+! not · Ctrl+Shift+% xor · .. range · , step range",
                "Symbolics & operators: Ctrl+. symbolic → · Ctrl+Shift+T transpose · Ctrl+8 cross · Ctrl+Shift+~ global define · Ctrl+= bold equal · Ctrl+Shift+Enter equation break",
                "Plots: Ctrl+2 XY · Ctrl+4 polar · Ctrl+5 contour · Ctrl+3 3D · drag 3D to orbit · scroll over 3D to zoom",
                "Math nav: Space expand selection · Tab/Shift+Tab next/prev slot · Arrows 2D navigate · Enter commit & advance below",
                "Templates & Undo: Alt+1..4 fraction/power/sqrt/parens · Ctrl/Cmd+Z undo · Ctrl+Y or Ctrl+Shift+Z redo (Shift+Z inserts ∞ in math edit) · Ctrl+D duplicate",
                "Canvas: Tab/Shift+Tab focus · Enter edit · F2 functions browser · Esc leave edit/clear · Ctrl+A select all regions · Ctrl+C/X/V copy/cut/paste regions · plain drag marquee · middle/Space drag pan · Arrows move 10 pt · Shift+Arrows resize · Delete removes",
                "Pages & View: PageUp/PageDown pages · Ctrl/Cmd+Plus/Minus/0 zoom the page (in math edit: = equality, - subscript, 0 ≥) · wheel or middle/Space drag pans",
            ] {
                ui.label(line);
            }
            ui.separator();
            let button = ui
                .button("Close")
                .on_hover_text("Close keyboard shortcuts (Esc)");
            if focus_pending {
                button.request_focus();
            }
            if button.clicked() {
                close = true;
            }
        });
        if close {
            self.close_dialogs();
        } else {
            self.dialog_focus_pending = false;
        }
    }

    fn show_about_dialog(&mut self, ctx: &egui::Context) {
        if !self.about_dialog_open {
            return;
        }
        let splash = self.art.splash(ctx);
        let mut close = false;
        let focus_pending = self.dialog_focus_pending;
        egui::Modal::new(egui::Id::unique("mathcrab-about-dialog")).show(ctx, |ui| {
            let width = 560.0;
            ui.set_max_width(width);
            if let Some(texture) = splash {
                ui.add(
                    egui::Image::from_texture(texture)
                        .fit_to_exact_size(Vec2::new(width, width * 10.0 / 16.0))
                        .corner_radius(10),
                );
            }
            ui.add_space(6.0);
            ui.heading("Mathcrab");
            ui.label(branding::version_line());
            ui.label("Live engineering calculations with units, written in Rust.");
            ui.label(format!("Licence: {}", env!("CARGO_PKG_LICENSE")));
            ui.hyperlink(env!("CARGO_PKG_REPOSITORY"));
            ui.separator();
            let button = ui.button("Close").on_hover_text("Close (Esc)");
            if focus_pending {
                button.request_focus();
            }
            if button.clicked() {
                close = true;
            }
        });
        if close {
            self.close_dialogs();
        } else {
            self.dialog_focus_pending = false;
        }
    }

    /// Paints the startup splash over everything; it holds, then fades (or
    /// disappears at once with reduce motion). Clicks and keys dismiss it.
    fn show_splash(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|input| input.time);
        let since = match self.splash {
            Splash::Off => return,
            Splash::Pending | Splash::Uploaded => None,
            Splash::Since(since) => Some(since),
        };
        let fade = if self.preferences.reduce_motion {
            0.0
        } else {
            SPLASH_FADE_S
        };
        let dismissed = ctx.input(|input| {
            input.pointer.any_pressed()
                || input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::Key { pressed: true, .. }))
        });
        let Some(texture) = self.art.splash(ctx) else {
            self.splash = Splash::Off;
            return;
        };
        // Start the clock one frame after the upload: decoding the artwork can
        // take a noticeable moment (especially in debug builds).
        self.splash = match self.splash {
            Splash::Pending => Splash::Uploaded,
            Splash::Uploaded => Splash::Since(now),
            other => other,
        };
        let elapsed = since.map_or(0.0, |since| now - since);
        if dismissed || elapsed >= SPLASH_HOLD_S + fade {
            self.splash = Splash::Off;
            ctx.request_repaint();
            return;
        }
        let opacity = if elapsed <= SPLASH_HOLD_S {
            1.0
        } else {
            (1.0 - (elapsed - SPLASH_HOLD_S) / fade) as f32
        };
        let screen = ctx.viewport_rect();
        let width = (screen.width() * 0.72)
            .min(screen.height() * 0.72 * 16.0 / 10.0)
            .min(720.0);
        let rect =
            egui::Rect::from_center_size(screen.center(), Vec2::new(width, width * 10.0 / 16.0));
        egui::Area::new(egui::Id::unique("mathcrab-splash"))
            .order(egui::Order::Foreground)
            .constrain(false)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                // Swallow clicks so they do not reach the worksheet underneath.
                let _ = ui.allocate_rect(screen, egui::Sense::click());
                let painter = ui.painter();
                painter.rect_filled(screen, 0.0, Color32::from_black_alpha(70));
                painter.add(
                    egui::Shadow {
                        offset: [0, 10],
                        blur: 32,
                        spread: 0,
                        color: Color32::from_black_alpha(90),
                    }
                    .as_shape(rect, 14),
                );
                egui::Image::from_texture(texture)
                    .corner_radius(14)
                    .paint_at(ui, rect);
                let strip_center_y = rect.bottom() - rect.height() * SPLASH_TEXT_STRIP * 0.5;
                let inset = rect.width() * 0.045;
                let font = FontId::new(
                    (rect.height() * 0.032).max(11.0),
                    egui::FontFamily::Name(UI_FONT_FAMILY.into()),
                );
                let ink = Color32::from_white_alpha(225);
                painter.text(
                    egui::pos2(rect.left() + inset, strip_center_y),
                    egui::Align2::LEFT_CENTER,
                    branding::version_line(),
                    font.clone(),
                    ink,
                );
                painter.text(
                    egui::pos2(rect.right() - inset, strip_center_y),
                    egui::Align2::RIGHT_CENTER,
                    "Starting…",
                    font,
                    ink,
                );
            });
        ctx.request_repaint();
    }

    fn update_window_title(&mut self, ctx: &egui::Context) {
        let title = self.document.window_title();
        if title != self.last_title {
            self.last_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }

    fn zoom_from_center(&mut self, factor: f32) {
        let anchor = Point {
            x: self.last_canvas_size.x / 2.0,
            y: self.last_canvas_size.y / 2.0,
        };
        self.model.view.zoom_at(anchor, factor);
        self.sync_zoom_preference();
    }

    fn active_region_contains_doc(&self, doc_point: Point) -> bool {
        let Some(region_id) = self.editor.active_region() else {
            return false;
        };
        let Some(region) = self
            .sheet
            .regions
            .iter()
            .find(|region| region.id == region_id)
        else {
            return false;
        };
        self.sheet.region_rect(region).contains(doc_point)
    }

    fn pointer_source_offset_at(&self, doc_point: Point) -> Option<usize> {
        if let Some(geometry) = &self.active_geometry
            && self.editor.active_region() == Some(geometry.region_id)
        {
            let local = Point {
                x: doc_point.x - geometry.content_origin.x,
                y: doc_point.y - geometry.content_origin.y,
            };
            return Some(geometry.source_offset_at(local));
        }
        if let Some(geometry) = &self.active_text_geometry
            && self.editor.active_region() == Some(geometry.region_id)
        {
            let text = self.editor.active_source()?;
            let local = Point {
                x: doc_point.x - geometry.content_origin.x,
                y: doc_point.y - geometry.content_origin.y,
            };
            return Some(geometry.geometry.hit_test(text, local));
        }
        None
    }

    fn pointer_rich_position_at(&self, doc_point: Point) -> Option<RichTextPosition> {
        let geometry = self.active_rich_geometry.as_ref()?;
        if self.editor.active_region() != Some(geometry.region_id) {
            return None;
        }
        let document = self.editor.region_rich_text_document(geometry.region_id)?;
        let local = Point {
            x: doc_point.x - geometry.content_origin.x,
            y: doc_point.y - geometry.content_origin.y,
        };
        Some(geometry.layout.hit_test(document, local))
    }

    fn pointer_rich_embedded_at(&self, doc_point: Point) -> Option<u64> {
        let geometry = self.active_rich_geometry.as_ref()?;
        if self.editor.active_region() != Some(geometry.region_id) {
            return None;
        }
        let local = Point {
            x: doc_point.x - geometry.content_origin.x,
            y: doc_point.y - geometry.content_origin.y,
        };
        geometry
            .layout
            .embedded_math_rect_at(local)
            .map(|(id, _)| id)
    }

    /// Hit-test a rich text region directly (used when entering edit mode on a
    /// double-click, before active geometry has been cached).
    fn rich_region_hit_at(
        &self,
        region_id: u64,
        doc_point: Point,
        painter: &egui::Painter,
    ) -> Option<(Option<u64>, Option<RichTextPosition>)> {
        let region = self.sheet.regions.iter().find(|r| r.id == region_id)?;
        let RegionDisplayKind::RichText {
            document, outcomes, ..
        } = &region.kind
        else {
            return None;
        };
        let page_origin = self.sheet.page_origin(region.page);
        let content_origin = Point {
            x: page_origin.x + region.pos.x + REGION_PADDING,
            y: page_origin.y + region.pos.y + REGION_PADDING,
        };
        let wrap_width = (region.bounds.width - 2.0 * REGION_PADDING).max(1.0);
        let active_embedded = (self.editor.active_region() == Some(region_id))
            .then(|| {
                self.editor
                    .active_rich_text_editor()
                    .and_then(|editor| editor.embedded_edit().map(|edit| (edit.id, &edit.editor)))
            })
            .flatten();
        let layout = layout_rich_region(
            document,
            outcomes,
            wrap_width,
            painter,
            self.model.view.zoom(),
            active_embedded,
        );
        let local = Point {
            x: doc_point.x - content_origin.x,
            y: doc_point.y - content_origin.y,
        };
        if let Some((id, _)) = layout.embedded_math_rect_at(local) {
            return Some((Some(id), None));
        }
        Some((None, Some(layout.hit_test(document, local))))
    }

    /// Place the live structural caret at a clicked point inside the active
    /// inline embedded math box.
    fn place_embedded_math_cursor_at(
        &mut self,
        id: u64,
        doc_point: Point,
        painter: &egui::Painter,
        shaper: &EguiShaper<'_>,
    ) -> bool {
        let Some(region_id) = self.editor.active_region() else {
            return false;
        };
        let Some(region) = self.sheet.regions.iter().find(|r| r.id == region_id) else {
            return false;
        };
        let RegionDisplayKind::RichText {
            document, outcomes, ..
        } = &region.kind
        else {
            return false;
        };
        let page_origin = self.sheet.page_origin(region.page);
        let content_origin = Point {
            x: page_origin.x + region.pos.x + REGION_PADDING,
            y: page_origin.y + region.pos.y + REGION_PADDING,
        };
        let wrap_width = (region.bounds.width - 2.0 * REGION_PADDING).max(1.0);
        let layout = {
            let active_embedded = self
                .editor
                .active_rich_text_editor()
                .and_then(|editor| editor.embedded_edit().map(|edit| (edit.id, &edit.editor)));
            layout_rich_region(
                document,
                outcomes,
                wrap_width,
                painter,
                self.model.view.zoom(),
                active_embedded,
            )
        };
        let mut math_origin = None;
        for line in &layout.lines {
            for segment in &line.segments {
                if let RichTextSegmentKind::EmbeddedMath {
                    id: seg_id,
                    metrics,
                    ..
                } = &segment.kind
                    && *seg_id == id
                {
                    math_origin = Some(Point {
                        x: content_origin.x + segment.x + EMBEDDED_MATH_PAD_X,
                        y: content_origin.y + line.baseline - metrics.baseline
                            + EMBEDDED_MATH_PAD_Y,
                    });
                }
            }
        }
        let Some(math_origin) = math_origin else {
            return false;
        };
        let local_math_point = Point {
            x: doc_point.x - math_origin.x,
            y: doc_point.y - math_origin.y,
        };
        let eval_text = self
            .editor
            .active_rich_text_editor()
            .and_then(|editor| {
                editor
                    .embedded_edit()
                    .map(|edit| embedded_eval_text_for_struct(&edit.editor, outcomes.get(&id)))
            })
            .flatten();
        let defined_names = self.defined_names_up_to(region_id);
        let unit_pred = |name: &str| is_unit_symbol_in_scope(name, &defined_names);
        let style = LayoutStyle::new(TEXT_FONT_SIZE);
        let slot_map = {
            let Some(editor) = self.editor.active_rich_text_editor() else {
                return false;
            };
            let Some(edit) = editor.embedded_edit() else {
                return false;
            };
            let (_, slot_map) = edit.editor.to_layout_box_with_eval_and_units(
                &style,
                shaper,
                eval_text.as_deref(),
                Some(&unit_pred),
            );
            slot_map
        };
        let Some(editor) = self.editor.active_rich_text_editor_mut() else {
            return false;
        };
        editor.place_embedded_cursor_at_point(local_math_point, &slot_map, shaper)
    }

    /// Double-click entry into a text, rich-text, or table region: open the
    /// editor and immediately place the caret at the clicked character (or
    /// inside an embedded math box) instead of at the start of the region.
    fn enter_region_from_double_click(
        &mut self,
        region_id: u64,
        doc_point: Point,
        painter: &egui::Painter,
        shaper: &EguiShaper<'_>,
    ) -> bool {
        let is_table = self
            .document
            .worksheet
            .region(region_id)
            .is_some_and(|region| matches!(region.kind, RegionKind::Table(_)));
        if is_table {
            return self.open_table_editor(region_id);
        }
        if !self.start_editing_region(region_id) {
            return false;
        }
        if self.editor.active_region() != Some(region_id) {
            return true;
        }
        if self.active_rich_text_editing() {
            if let Some((Some(embedded_id), _)) =
                self.rich_region_hit_at(region_id, doc_point, painter)
            {
                let entered = self
                    .editor
                    .active_rich_text_editor_mut()
                    .is_some_and(|editor| {
                        editor.enter_embedded_math_edit_from_statement(embedded_id, false)
                    });
                if entered {
                    self.place_embedded_math_cursor_at(embedded_id, doc_point, painter, shaper);
                }
            } else if let Some((None, Some(rich_pos))) =
                self.rich_region_hit_at(region_id, doc_point, painter)
                && let Some(editor) = self.editor.active_rich_text_editor_mut()
            {
                editor.set_caret(rich_pos);
            }
        } else if self.editor.region_is_text(region_id)
            && let Some(region) = self
                .sheet
                .regions
                .iter()
                .find(|region| region.id == region_id)
            && let RegionDisplayKind::Text { text, .. } = &region.kind
        {
            let page_origin = self.sheet.page_origin(region.page);
            let content_origin = Point {
                x: page_origin.x + region.pos.x + REGION_PADDING,
                y: page_origin.y + region.pos.y + REGION_PADDING,
            };
            let wrap_width = (region.bounds.width - 2.0 * REGION_PADDING).max(1.0);
            let geometry = TextGeometry::new_with_measurer(
                text,
                wrap_width,
                TEXT_FONT_SIZE,
                TEXT_LINE_HEIGHT,
                shaper,
            );
            let local = Point {
                x: doc_point.x - content_origin.x,
                y: doc_point.y - content_origin.y,
            };
            let offset = geometry.hit_test(text, local);
            self.editor.set_caret(offset);
        }
        true
    }

    fn paint_find_highlights(
        &self,
        painter: &egui::Painter,
        region: &RegionDisplay,
        canvas_min: Pos2,
        _palette: Palette,
        shaper: &EguiShaper<'_>,
    ) {
        if !self.find_open || self.find_state.matches.is_empty() {
            return;
        }
        let page_origin = self.sheet.page_origin(region.page);
        let content_origin = Point {
            x: page_origin.x + region.pos.x + REGION_PADDING,
            y: page_origin.y + region.pos.y + REGION_PADDING,
        };
        let zoom = self.model.view.zoom();
        let highlight_all = self.find_options.highlight_all;
        for (index, matched) in self.find_state.matches.iter().enumerate() {
            if matched.region_id() != region.id {
                continue;
            }
            let is_current = self.find_state.current == Some(index);
            if !is_current && !highlight_all {
                continue;
            }
            let (fill, border, border_width) = if is_current {
                (
                    Color32::from_rgba_unmultiplied(255, 110, 0, 130),
                    Color32::from_rgb(0xa8, 0x24, 0x00),
                    2.5,
                )
            } else {
                (
                    Color32::from_rgba_unmultiplied(255, 210, 30, 85),
                    Color32::from_rgb(0x9a, 0x6b, 0x00),
                    1.5,
                )
            };
            let active_embedded = (self.editor.active_region() == Some(region.id))
                .then(|| {
                    self.editor.active_rich_text_editor().and_then(|editor| {
                        editor.embedded_edit().map(|edit| (edit.id, &edit.editor))
                    })
                })
                .flatten();
            let rects: Vec<DocRect> = match (&region.kind, matched.location) {
                (RegionDisplayKind::Text { text, .. }, MatchLocation::Text { start, end, .. }) => {
                    let wrap_width = (region.bounds.width - 2.0 * REGION_PADDING).max(1.0);
                    let geometry = TextGeometry::new_with_measurer(
                        text,
                        wrap_width,
                        TEXT_FONT_SIZE,
                        TEXT_LINE_HEIGHT,
                        shaper,
                    );
                    let range = start.min(text.len())..end.min(text.len());
                    geometry.selection_rects(text, &range)
                }
                (
                    RegionDisplayKind::RichText {
                        document, outcomes, ..
                    },
                    MatchLocation::RichText {
                        paragraph,
                        start,
                        end,
                        ..
                    },
                ) => {
                    let wrap_width = (region.bounds.width - 2.0 * REGION_PADDING).max(1.0);
                    let layout = layout_rich_region(
                        document,
                        outcomes,
                        wrap_width,
                        painter,
                        zoom,
                        active_embedded,
                    );
                    layout.selection_rects(
                        document,
                        RichTextPosition::new(paragraph, start),
                        RichTextPosition::new(paragraph, end),
                    )
                }
                (
                    RegionDisplayKind::RichText {
                        document, outcomes, ..
                    },
                    MatchLocation::EmbeddedMath { id, .. },
                ) => {
                    let wrap_width = (region.bounds.width - 2.0 * REGION_PADDING).max(1.0);
                    let layout = layout_rich_region(
                        document,
                        outcomes,
                        wrap_width,
                        painter,
                        zoom,
                        active_embedded,
                    );
                    layout
                        .lines
                        .iter()
                        .flat_map(|line| {
                            line.segments.iter().filter_map(move |segment| {
                                let RichTextSegmentKind::EmbeddedMath { id: seg_id, .. } =
                                    &segment.kind
                                else {
                                    return None;
                                };
                                (*seg_id == id).then(|| {
                                    DocRect::new(
                                        segment.x,
                                        line.baseline - line.ascent,
                                        segment.width.max(1.0),
                                        line.height.max(1.0),
                                    )
                                })
                            })
                        })
                        .collect()
                }
                (
                    RegionDisplayKind::Math { source, layout, .. },
                    MatchLocation::Math { start, end, .. },
                ) => {
                    let style = LayoutStyle::new(MATH_FONT_SIZE);
                    let geometry = MathGeometry::from_math_layout(source, layout, &style);
                    geometry.selection_rects(&(start..end))
                }
                _ => Vec::new(),
            };
            for rect in rects {
                let screen =
                    local_rect_to_screen(&self.model.view, rect, content_origin, canvas_min);
                let expanded = screen.expand(1.0);
                painter.rect_filled(expanded, 1.5, fill);
                painter.rect_stroke(
                    expanded,
                    1.5,
                    Stroke::new(border_width, border),
                    StrokeKind::Inside,
                );
            }
        }
    }
    fn prepare_image_textures(&mut self, ctx: &egui::Context) -> HashMap<u64, egui::TextureHandle> {
        let mut entries = Vec::new();
        for region in &self.sheet.document_regions {
            if let DocumentRegionKind::Image { content } = &region.kind {
                entries.push((region.id, content.clone()));
            }
        }
        let base_dir = self.document.path.as_deref().and_then(Path::parent);
        let mut out = HashMap::new();
        for (id, content) in entries {
            let Ok(bytes) = document_regions::image_content_bytes(&content, base_dir) else {
                continue;
            };
            let mut hash = 1_469_598_103_934_665_603_u64;
            for byte in &bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(1_099_511_628_211);
            }
            hash ^= bytes.len() as u64;
            let key = (id, hash);
            if !self.art.images.contains_key(&key)
                && let Ok(decoded) = document_regions::decode_image_bytes(&bytes)
            {
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [decoded.width as usize, decoded.height as usize],
                    &decoded.rgba,
                );
                let handle = ctx.load_texture(
                    format!("mathcrab-image-{id}-{hash}"),
                    image,
                    egui::TextureOptions::LINEAR,
                );
                self.art.images.insert(key, handle);
            }
            if let Some(handle) = self.art.images.get(&key) {
                out.insert(id, handle.clone());
            }
        }
        out
    }

    fn paint_canvas(&mut self, ui: &mut egui::Ui) {
        let available = ui.available_size();
        let (canvas_rect, response) =
            ui.allocate_exact_size(available, egui::Sense::click_and_drag());
        if canvas_rect.width() <= 0.0 || canvas_rect.height() <= 0.0 {
            return;
        }
        self.last_canvas_size = canvas_rect.size();
        let widest_page_width = self
            .sheet
            .pages
            .iter()
            .map(|p| p.width)
            .fold(0.0_f32, f32::max);
        let document_bottom = self
            .sheet
            .pages
            .iter()
            .map(|page| page.origin.y + page.height)
            .fold(0.0_f32, f32::max);
        self.model
            .view
            .center_horizontally(canvas_rect.width(), widest_page_width);
        let canvas_summary = self.accessible_summary();
        response.widget_info(|| {
            let mut info = egui::WidgetInfo::new(egui::accesskit::Role::Canvas);
            info.label = Some("Worksheet canvas".to_string());
            info.current_text_value = Some(canvas_summary.clone());
            info
        });
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_description(
                "Tab and Shift+Tab move focus through the toolbar, canvas and regions. Arrow keys move the selected region by 10 points, Shift+Arrow resizes, Enter edits, Delete removes and PageUp/PageDown change pages.",
            );
        });
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    tab: false,
                    escape: true,
                },
            );
        });

        // Keyboard zoom shortcuts work even without the pointer over the canvas.
        // Ctrl+Minus is reserved for subscript inside an active editor.
        // Ctrl+= at a live insertion point inserts the comparison operator.
        let editing_for_zoom = self.active_math_editing() || self.insertion_point().is_some();
        let mut key_zoom_in = false;
        let mut key_zoom_out = false;
        let mut key_zoom_reset = false;
        ui.input(|input| {
            for event in &input.events {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    continue;
                };
                let command = modifiers.command || modifiers.ctrl;
                if !command || modifiers.alt {
                    continue;
                }
                if modifiers.shift && *key != egui::Key::Plus {
                    continue;
                }
                match key {
                    egui::Key::Plus if !self.active_math_editing() => key_zoom_in = true,
                    egui::Key::Equals if !editing_for_zoom => key_zoom_in = true,
                    egui::Key::Minus if !self.editor.is_editing() => key_zoom_out = true,
                    egui::Key::Num0 if !editing_for_zoom => key_zoom_reset = true,
                    _ => {}
                }
            }
        });
        if key_zoom_in {
            self.zoom_from_center(1.1);
            self.model
                .view
                .center_horizontally(canvas_rect.width(), widest_page_width);
        }
        if key_zoom_out {
            self.zoom_from_center(1.0 / 1.1);
            self.model
                .view
                .center_horizontally(canvas_rect.width(), widest_page_width);
        }
        if key_zoom_reset {
            self.model.view.reset();
            self.model
                .view
                .center_horizontally(canvas_rect.width(), widest_page_width);
            self.sync_zoom_preference();
        }

        let canvas_min = canvas_rect.min;
        let shaper_painter = ui.painter_at(canvas_rect);
        let shaper = EguiShaper::new(&shaper_painter, self.model.view.zoom());
        let image_textures = self.prepare_image_textures(ui.ctx());
        let presentation = self.document.worksheet.page_presentation;
        let margins = self.effective_margins();
        let saved_date = page_presentation::saved_date_for_path(self.document.path.as_deref());
        let header_file_name = page_presentation::file_name_display(
            self.document.path.as_deref(),
            &self.document.worksheet.title,
        );
        let header_file_path = page_presentation::file_path_display(self.document.path.as_deref());

        // Keep active text geometry synchronized with real proportional font metrics
        // for exact pointer hit-testing and drag selection.
        if let Some(region_id) = self.editor.active_region()
            && self.editor.region_is_text(region_id)
            && let Some(region) = self.sheet.regions.iter().find(|r| r.id == region_id)
            && let RegionDisplayKind::Text { text, .. } = &region.kind
        {
            let page_origin = self.sheet.page_origin(region.page);
            let content_origin = Point {
                x: page_origin.x + region.pos.x + REGION_PADDING,
                y: page_origin.y + region.pos.y + REGION_PADDING,
            };
            let wrap_width = (region.bounds.width - 2.0 * REGION_PADDING).max(1.0);
            let geometry = TextGeometry::new_with_measurer(
                text,
                wrap_width,
                TEXT_FONT_SIZE,
                TEXT_LINE_HEIGHT,
                &shaper,
            );
            self.active_text_geometry = Some(ActiveTextGeometry {
                region_id,
                content_origin,
                geometry,
            });
        }
        self.active_rich_geometry = None;
        if let Some(region_id) = self.editor.active_region()
            && self.editor.region_is_rich_text(region_id)
            && let Some(region) = self.sheet.regions.iter().find(|r| r.id == region_id)
            && let RegionDisplayKind::RichText {
                document, outcomes, ..
            } = &region.kind
        {
            let page_origin = self.sheet.page_origin(region.page);
            let content_origin = Point {
                x: page_origin.x + region.pos.x + REGION_PADDING,
                y: page_origin.y + region.pos.y + REGION_PADDING,
            };
            let wrap_width = (region.bounds.width - 2.0 * REGION_PADDING).max(1.0);
            let active_embedded = self
                .editor
                .active_rich_text_editor()
                .and_then(|editor| editor.embedded_edit().map(|edit| (edit.id, &edit.editor)));
            let layout = layout_rich_region(
                document,
                outcomes,
                wrap_width,
                &shaper_painter,
                self.model.view.zoom(),
                active_embedded,
            );
            self.active_rich_geometry = Some(ActiveRichGeometry {
                region_id,
                content_origin,
                layout,
            });
        }

        let pointer = ui.input(|input| input.pointer.hover_pos());
        let (scroll_delta, zoom_delta) =
            ui.input(|input| (input.smooth_scroll_delta, input.zoom_delta()));
        if let Some(pointer) = pointer
            && canvas_rect.contains(pointer)
        {
            let anchor = Point {
                x: pointer.x - canvas_min.x,
                y: pointer.y - canvas_min.y,
            };
            let plot3d_under_pointer = {
                let doc_point = self.model.view.screen_to_doc(anchor);
                self.plot3d_hit_at_doc(doc_point)
            };
            if let Some(region_id) = plot3d_under_pointer {
                let factor = if (zoom_delta - 1.0).abs() > 1e-4 {
                    f64::from(zoom_delta)
                } else if scroll_delta != Vec2::ZERO {
                    (f64::from(scroll_delta.y) * 0.0025).exp()
                } else {
                    1.0
                };
                if (factor - 1.0).abs() > 1.0e-6 {
                    let before = self.capture_snapshot();
                    if let Some(region) = self.document.worksheet.region_mut(region_id)
                        && let mathcrab_document::RegionKind::Plot(plot) = &mut region.kind
                    {
                        let spec = plot.plot.plot3d.get_or_insert_with(Default::default);
                        spec.zoom_by(factor);
                    }
                    self.finish_structural("zoom 3D plot", before);
                }
            } else if (zoom_delta - 1.0).abs() > 1e-4 {
                self.model.view.zoom_at(anchor, zoom_delta);
                self.model
                    .view
                    .center_horizontally(canvas_rect.width(), widest_page_width);
                self.sync_zoom_preference();
            } else if scroll_delta != Vec2::ZERO {
                // A page dragged below its resting position may stay there;
                // the wheel never pushes it further down.
                let top = self.model.view.pan().y;
                self.model.view.pan_by(scroll_delta.x, scroll_delta.y);
                self.model
                    .view
                    .clamp_vertically(canvas_rect.height(), document_bottom, top);
                self.model
                    .view
                    .center_horizontally(canvas_rect.width(), widest_page_width);
            }
        }

        let primary_down = ui.input(|input| input.pointer.primary_down());
        let mut handled_region_drag = false;

        // Editing drag-selection takes precedence inside the active region.
        if self.editor.is_editing()
            && !self.active_math_editing()
            && !self.active_rich_text_editing()
            && response.drag_started_by(egui::PointerButton::Primary)
            && let Some(position) = response.interact_pointer_pos()
        {
            let canvas_point = Point {
                x: position.x - canvas_min.x,
                y: position.y - canvas_min.y,
            };
            let doc_point = self.model.view.screen_to_doc(canvas_point);
            if self.active_region_contains_doc(doc_point)
                && let Some(offset) = self.pointer_source_offset_at(doc_point)
                && let Some(region_id) = self.editor.active_region()
            {
                self.drag_selection_anchor = Some((region_id, offset));
                self.editor.set_caret(offset);
                self.history.break_coalescing();
                handled_region_drag = true;
            }
        }
        if self.editor.is_editing()
            && self.active_rich_text_editing()
            && response.drag_started_by(egui::PointerButton::Primary)
            && let Some(position) = response.interact_pointer_pos()
        {
            let canvas_point = Point {
                x: position.x - canvas_min.x,
                y: position.y - canvas_min.y,
            };
            let doc_point = self.model.view.screen_to_doc(canvas_point);
            if self.active_region_contains_doc(doc_point)
                && let Some(rich_pos) = self.pointer_rich_position_at(doc_point)
                && let Some(region_id) = self.editor.active_region()
            {
                self.commit_active_embedded_edit();
                if let Some(editor) = self.editor.active_rich_text_editor_mut() {
                    editor.set_caret(rich_pos);
                }
                self.rich_drag_anchor = Some((region_id, rich_pos));
                self.history.break_coalescing();
                handled_region_drag = true;
            }
        }
        if let Some((region_id, anchor)) = self.rich_drag_anchor {
            if !primary_down {
                self.rich_drag_anchor = None;
                handled_region_drag = true;
            } else if response.dragged_by(egui::PointerButton::Primary) {
                let position = response
                    .interact_pointer_pos()
                    .or_else(|| ui.input(|input| input.pointer.interact_pos()));
                if let Some(position) = position
                    && self.editor.active_region() == Some(region_id)
                {
                    let canvas_point = Point {
                        x: position.x - canvas_min.x,
                        y: position.y - canvas_min.y,
                    };
                    let doc_point = self.model.view.screen_to_doc(canvas_point);
                    if let Some(rich_pos) = self.pointer_rich_position_at(doc_point)
                        && let Some(editor) = self.editor.active_rich_text_editor_mut()
                    {
                        editor.set_selection(anchor, rich_pos);
                    }
                }
                handled_region_drag = true;
            }
        }
        if let Some((region_id, anchor)) = self.drag_selection_anchor {
            if !primary_down {
                self.drag_selection_anchor = None;
                handled_region_drag = true;
            } else if response.dragged_by(egui::PointerButton::Primary) {
                let position = response
                    .interact_pointer_pos()
                    .or_else(|| ui.input(|input| input.pointer.interact_pos()));
                if let Some(position) = position
                    && self.editor.active_region() == Some(region_id)
                {
                    let canvas_point = Point {
                        x: position.x - canvas_min.x,
                        y: position.y - canvas_min.y,
                    };
                    let doc_point = self.model.view.screen_to_doc(canvas_point);
                    if let Some(offset) = self.pointer_source_offset_at(doc_point) {
                        self.editor.set_selection(anchor, offset);
                    }
                }
                handled_region_drag = true;
            }
        }

        // Start a region move or resize drag when not editing or placing.
        if self.placement.is_none()
            && !self.editor.is_editing()
            && self.drag_selection_anchor.is_none()
            && self.rich_drag_anchor.is_none()
            && self.region_drag.is_none()
            && self.resize_drag.is_none()
            && response.drag_started_by(egui::PointerButton::Primary)
        {
            let press_screen = ui
                .input(|input| input.pointer.press_origin())
                .or_else(|| response.interact_pointer_pos())
                .unwrap_or(canvas_min);
            let press_canvas = Point {
                x: press_screen.x - canvas_min.x,
                y: press_screen.y - canvas_min.y,
            };
            let press_doc = self.model.view.screen_to_doc(press_canvas);
            let press_on_plot_field = self.plot_field_at_doc(press_doc).is_some();
            if !press_on_plot_field && self.plot_field_edit.is_some() {
                self.finish_plot_field_edit();
            }
            let mut started = false;
            let space_pan = ui.input(|input| input.key_down(egui::Key::Space));

            let selected_handle = if press_on_plot_field || space_pan {
                None
            } else {
                self.model.selected_region.and_then(|selected_id| {
                    let bounds = self.sheet.bounds_for_id(selected_id)?;
                    let rect = if let Some(region) = self
                        .sheet
                        .regions
                        .iter()
                        .find(|region| region.id == selected_id)
                    {
                        if matches!(region.kind, RegionDisplayKind::Math { .. }) {
                            self.math_region_live_doc_rect(region, &shaper)
                        } else {
                            self.sheet.region_rect(region)
                        }
                    } else {
                        let region = self.sheet.document_region(selected_id)?;
                        self.sheet.document_region_rect(region)
                    };
                    Some((selected_id, resize_handle_grab_doc_rect(rect), bounds))
                })
            };
            if let Some((selected_id, handle, bounds)) = selected_handle
                && handle.contains(press_doc)
            {
                self.flush_editor_journal();
                let before = self.capture_snapshot();
                self.resize_drag = Some(ResizeDrag {
                    region_id: selected_id,
                    before,
                    start_doc: press_doc,
                    start_bounds: bounds,
                });
                started = true;
            }

            let press_on_plot3d = if !started && !press_on_plot_field && !space_pan {
                self.plot3d_hit_at_doc(press_doc)
            } else {
                None
            };
            if !started && let Some(region_id) = press_on_plot3d {
                if self.plot_field_edit.is_some() {
                    self.finish_plot_field_edit();
                }
                self.model.selected_region = Some(region_id);
                if let Some(region) = self
                    .sheet
                    .regions
                    .iter()
                    .find(|region| region.id == region_id)
                {
                    self.current_page = region.page;
                }
                self.flush_editor_journal();
                let before = self.capture_snapshot();
                self.plot3d_drag = Some(Plot3DDrag {
                    region_id,
                    before,
                    last_screen: press_screen,
                });
                started = true;
            }

            let hit_info = if press_on_plot_field || started || space_pan {
                None
            } else {
                self.sheet.hit_test(press_doc).and_then(|hit| {
                    if let Some(region) = self.sheet.regions.iter().find(|region| region.id == hit)
                    {
                        Some((hit, region.page, self.sheet.region_rect(region)))
                    } else {
                        self.sheet.document_region(hit).map(|region| {
                            (hit, region.page, self.sheet.document_region_rect(region))
                        })
                    }
                })
            };
            if !started && let Some((hit, page, rect)) = hit_info {
                self.model.set_selection(Some(hit));
                self.current_page = page;
                let draggable =
                    self.document.worksheet.region(hit).is_some_and(|region| {
                        !matches!(
                            region.kind,
                            RegionKind::Area(_) | RegionKind::SolveBlock(_) | RegionKind::PageBreak
                        )
                    }) || document_regions::parent_area_of(&self.document.worksheet, hit).is_some();
                if draggable {
                    self.flush_editor_journal();
                    let before = self.capture_snapshot();
                    let area_bounds =
                        document_regions::parent_area_of(&self.document.worksheet, hit).and_then(
                            |area_id| {
                                let page = document_regions::top_level_region_id(
                                    &self.document.worksheet,
                                    area_id,
                                )
                                .and_then(|top| self.document.worksheet.region_page(top))
                                .unwrap_or(page);
                                let visual = self.sheet.layout.area(area_id)?;
                                Some((
                                    page,
                                    visual.pos,
                                    visual.width,
                                    visual.height,
                                    visual.collapsed_height,
                                ))
                            },
                        );
                    self.region_drag = Some(RegionDrag {
                        region_id: hit,
                        before,
                        grab_offset: Point {
                            x: press_doc.x - rect.x,
                            y: press_doc.y - rect.y,
                        },
                        last_doc: Some(press_doc),
                        area_bounds,
                    });
                }
                started = true;
            }
            if !started
                && !space_pan
                && self.placement.is_none()
                && page_at_doc_point(&self.document.worksheet, press_doc).is_some()
            {
                self.marquee = Some(MarqueeDrag {
                    start_doc: press_doc,
                    current_doc: press_doc,
                });
                started = true;
            }
            if started {
                handled_region_drag = true;
            }
        }

        // Continue an active 3D camera-orbit drag.
        if self.plot3d_drag.is_some() {
            handled_region_drag = true;
            if !primary_down {
                let drag = self.plot3d_drag.take().expect("checked 3D drag");
                self.finish_structural("orbit 3D plot", drag.before);
            } else if response.dragged_by(egui::PointerButton::Primary) {
                let position = response
                    .interact_pointer_pos()
                    .or_else(|| ui.input(|input| input.pointer.interact_pos()));
                if let Some(position) = position {
                    let (region_id, last_screen) = {
                        let drag = self.plot3d_drag.as_ref().expect("checked 3D drag");
                        (drag.region_id, drag.last_screen)
                    };
                    let delta = Vec2::new(position.x - last_screen.x, position.y - last_screen.y);
                    if delta != Vec2::ZERO {
                        if let Some(region) = self.document.worksheet.region_mut(region_id)
                            && let mathcrab_document::RegionKind::Plot(plot) = &mut region.kind
                        {
                            let spec = plot.plot.plot3d.get_or_insert_with(Default::default);
                            spec.orbit(-f64::from(delta.x) * 0.6, f64::from(delta.y) * 0.6);
                        }
                        self.structure_revision = self.structure_revision.wrapping_add(1);
                        self.sync_sheet_if_needed();
                    }
                    if let Some(drag) = self.plot3d_drag.as_mut() {
                        drag.last_screen = position;
                    }
                }
            }
        }

        // Continue an active rubber-band marquee selection drag.
        if let Some(mut marquee) = self.marquee {
            handled_region_drag = true;
            if !primary_down {
                let marquee = self.marquee.take().expect("checked marquee drag");
                if let Some(page) = page_at_doc_point(&self.document.worksheet, marquee.start_doc) {
                    let origin = self.sheet.page_origin(page);
                    let start_local = Point {
                        x: marquee.start_doc.x - origin.x,
                        y: marquee.start_doc.y - origin.y,
                    };
                    let current_local = Point {
                        x: marquee.current_doc.x - origin.x,
                        y: marquee.current_doc.y - origin.y,
                    };
                    let local = DocRect::new(
                        start_local.x.min(current_local.x),
                        start_local.y.min(current_local.y),
                        (start_local.x - current_local.x).abs(),
                        (start_local.y - current_local.y).abs(),
                    );
                    let mut candidates = Vec::new();
                    for region in &self.sheet.regions {
                        if region.page == page {
                            candidates.push((
                                region.id,
                                region.page,
                                DocRect::new(
                                    region.pos.x,
                                    region.pos.y,
                                    region.bounds.width,
                                    region.bounds.height,
                                ),
                            ));
                        }
                    }
                    for region in &self.sheet.document_regions {
                        if region.page == page
                            && !matches!(region.kind, DocumentRegionKind::Area { .. })
                        {
                            candidates.push((
                                region.id,
                                region.page,
                                DocRect::new(
                                    region.pos.x,
                                    region.pos.y,
                                    region.bounds.width,
                                    region.bounds.height,
                                ),
                            ));
                        }
                    }
                    let ids = document_regions::regions_in_marquee(candidates, page, local);
                    self.model.set_selection_many(ids);
                }
            } else if response.dragged_by(egui::PointerButton::Primary)
                && let Some(position) = response
                    .interact_pointer_pos()
                    .or_else(|| ui.input(|input| input.pointer.interact_pos()))
            {
                let canvas_point = Point {
                    x: position.x - canvas_min.x,
                    y: position.y - canvas_min.y,
                };
                marquee.current_doc = self.model.view.screen_to_doc(canvas_point);
                self.marquee = Some(marquee);
            }
        }

        // Continue an active region move drag.
        if self.region_drag.is_some() {
            handled_region_drag = true;
            if !primary_down {
                let drag = self.region_drag.take().expect("checked region drag");
                let region_id = drag.region_id;
                let parent_area =
                    document_regions::parent_area_of(&self.document.worksheet, region_id);
                if let Some(area_id) = parent_area {
                    let stays_inside =
                        if let Some((drag_page, drag_pos, drag_width, drag_height, drag_header)) =
                            drag.area_bounds
                        {
                            drag.last_doc
                                .and_then(|pointer| {
                                    let page =
                                        page_at_doc_point(&self.document.worksheet, pointer)?;
                                    if page != drag_page {
                                        return Some(false);
                                    }
                                    let origin = self.sheet.page_origin(page);
                                    let local_x = pointer.x - origin.x;
                                    let local_y = pointer.y - origin.y;
                                    Some(
                                        local_x >= drag_pos.x
                                            && local_x <= drag_pos.x + drag_width
                                            && local_y >= drag_pos.y + drag_header
                                            && local_y <= drag_pos.y + drag_height,
                                    )
                                })
                                .unwrap_or(false)
                        } else {
                            drag.last_doc.is_some_and(|pointer_doc| {
                                self.area_body_under_doc_point(pointer_doc)
                                    .is_some_and(|(_, target_area, _, _)| target_area == area_id)
                            })
                        };
                    if !stays_inside
                        && let Some(new_id) = {
                            let page = drag
                                .last_doc
                                .and_then(|pointer| {
                                    page_at_doc_point(&self.document.worksheet, pointer)
                                })
                                .or_else(|| {
                                    document_regions::top_level_region_id(
                                        &self.document.worksheet,
                                        area_id,
                                    )
                                    .and_then(|top| self.document.worksheet.region_page(top))
                                })
                                .unwrap_or(self.current_page);
                            let origin = self.sheet.page_origin(page);
                            let raw_pos = drag.last_doc.map_or(
                                mathcrab_document::Position::default(),
                                |pointer| mathcrab_document::Position {
                                    x: (pointer.x - drag.grab_offset.x - origin.x).max(0.0),
                                    y: (pointer.y - drag.grab_offset.y - origin.y).max(0.0),
                                },
                            );
                            let bounds = self.selected_region_bounds(region_id);
                            let pos = clamp_position_to_page(
                                &self.document.worksheet,
                                page,
                                raw_pos,
                                bounds,
                            );
                            let detached = document_regions::detach_area_child(
                                &mut self.document.worksheet,
                                region_id,
                                page,
                                pos,
                                None,
                            );
                            if let Some(new_id) = detached {
                                if !self.editor.duplicate_region_source(region_id, new_id) {
                                    self.editor.ensure_region_from_worksheet(
                                        &self.document.worksheet,
                                        new_id,
                                    );
                                }
                                self.editor.remove_region_source(region_id);
                                self.model.set_selection(Some(new_id));
                                self.pending_region_focus = Some(new_id);
                                self.current_page = page;
                                self.structure_revision = self.structure_revision.wrapping_add(1);
                                self.sync_sheet_if_needed();
                            }
                            detached
                        }
                    {
                        let _ = new_id;
                    }
                } else if self.document.worksheet.region(region_id).is_some() {
                    let bounds = self.selected_region_bounds(region_id);
                    let pointer_target_area = drag
                        .last_doc
                        .and_then(|pointer| self.area_body_under_doc_point(pointer));
                    let center_target_area = drag.last_doc.and_then(|pointer| {
                        let target = Point {
                            x: pointer.x - drag.grab_offset.x,
                            y: pointer.y - drag.grab_offset.y,
                        };
                        let center = Point {
                            x: target.x + bounds.width * 0.5,
                            y: target.y + bounds.height * 0.5,
                        };
                        self.area_body_under_doc_point(center)
                    });
                    let target_area = pointer_target_area.or(center_target_area);
                    if let Some((page, area_id, area_visual_pos, _)) = target_area {
                        let locked = self.document.worksheet.region(area_id).is_some_and(
                            |region| matches!(&region.kind, RegionKind::Area(area) if area.locked),
                        );
                        if locked {
                            self.status_notice = Some("Area is locked".to_string());
                        } else {
                            let page_origin = self.sheet.page_origin(page);
                            let target_doc = drag.last_doc.map_or(
                                Point {
                                    x: page_origin.x
                                        + area_visual_pos.x
                                        + document_regions::AREA_CHILD_INDENT_PT,
                                    y: page_origin.y
                                        + area_visual_pos.y
                                        + AREA_HEADER_HEIGHT_PT
                                        + 4.0,
                                },
                                |pointer| Point {
                                    x: pointer.x - drag.grab_offset.x,
                                    y: pointer.y - drag.grab_offset.y,
                                },
                            );
                            let local_pos = mathcrab_document::Position {
                                x: (target_doc.x - page_origin.x - area_visual_pos.x)
                                    .max(document_regions::AREA_CHILD_INDENT_PT),
                                y: (target_doc.y - page_origin.y - area_visual_pos.y)
                                    .max(AREA_HEADER_HEIGHT_PT + 2.0),
                            };
                            if document_regions::adopt_region_into_area(
                                &mut self.document.worksheet,
                                area_id,
                                region_id,
                                local_pos,
                            ) {
                                self.model.set_selection(Some(region_id));
                                self.current_page = page;
                                self.structure_revision = self.structure_revision.wrapping_add(1);
                                self.sync_sheet_if_needed();
                            }
                        }
                    }
                }
                self.finish_structural("move region", drag.before);
            } else if response.dragged_by(egui::PointerButton::Primary) {
                let (region_id, grab_offset) = {
                    let drag = self.region_drag.as_ref().expect("checked region drag");
                    (drag.region_id, drag.grab_offset)
                };
                let position = response
                    .interact_pointer_pos()
                    .or_else(|| ui.input(|input| input.pointer.interact_pos()));
                if let Some(position) = position {
                    let canvas_point = Point {
                        x: position.x - canvas_min.x,
                        y: position.y - canvas_min.y,
                    };
                    let doc_point = self.model.view.screen_to_doc(canvas_point);
                    if let Some(drag) = self.region_drag.as_mut() {
                        drag.last_doc = Some(doc_point);
                    }
                    let target = Point {
                        x: doc_point.x - grab_offset.x,
                        y: doc_point.y - grab_offset.y,
                    };
                    let bounds = self.selected_region_bounds(region_id);
                    if let Some(area_id) =
                        document_regions::parent_area_of(&self.document.worksheet, region_id)
                    {
                        let page = document_regions::top_level_region_id(
                            &self.document.worksheet,
                            area_id,
                        )
                        .and_then(|top| self.document.worksheet.region_page(top))
                        .unwrap_or(self.current_page);
                        let page_origin = self.sheet.page_origin(page);
                        if let Some(visual) = self.sheet.layout.area(area_id) {
                            let local = mathcrab_document::Position {
                                x: (target.x - page_origin.x - visual.pos.x).max(0.0),
                                y: (target.y - page_origin.y - visual.pos.y)
                                    .max(AREA_HEADER_HEIGHT_PT + 2.0),
                            };
                            if document_regions::set_area_child_position(
                                &mut self.document.worksheet,
                                region_id,
                                local,
                            ) {
                                self.structure_revision = self.structure_revision.wrapping_add(1);
                                self.sync_sheet_if_needed();
                            }
                        }
                    } else if move_region_to_doc_point(
                        &mut self.document.worksheet,
                        region_id,
                        target,
                        bounds,
                    ) {
                        if let Some(page) = self.document.worksheet.region_page(region_id) {
                            self.current_page = page;
                        }
                        self.structure_revision = self.structure_revision.wrapping_add(1);
                        self.sync_sheet_if_needed();
                    }
                }
            }
        }

        // Continue an active resize drag.
        if self.resize_drag.is_some() {
            handled_region_drag = true;
            if !primary_down {
                let drag = self.resize_drag.take().expect("checked resize drag");
                self.finish_structural("resize region", drag.before);
            } else if response.dragged_by(egui::PointerButton::Primary) {
                let (region_id, start_doc, start_bounds) = {
                    let drag = self.resize_drag.as_ref().expect("checked resize drag");
                    (drag.region_id, drag.start_doc, drag.start_bounds)
                };
                let position = response
                    .interact_pointer_pos()
                    .or_else(|| ui.input(|input| input.pointer.interact_pos()));
                if let Some(position) = position {
                    let canvas_point = Point {
                        x: position.x - canvas_min.x,
                        y: position.y - canvas_min.y,
                    };
                    let doc_point = self.model.view.screen_to_doc(canvas_point);
                    let delta_x = doc_point.x - start_doc.x;
                    let delta_y = doc_point.y - start_doc.y;
                    let is_image = matches!(
                        self.document.worksheet.region(region_id).map(|r| &r.kind),
                        Some(RegionKind::Image(_))
                    );
                    if is_image {
                        if document_regions::resize_image_by(
                            &mut self.document.worksheet,
                            region_id,
                            delta_x,
                            delta_y,
                        ) {
                            self.structure_revision = self.structure_revision.wrapping_add(1);
                            self.sync_sheet_if_needed();
                        }
                    } else {
                        let (min_width, min_height) = match self
                            .document
                            .worksheet
                            .region(region_id)
                            .map(|region| &region.kind)
                        {
                            Some(mathcrab_document::RegionKind::Plot(_)) => {
                                (plot_ui::MIN_PLOT_WIDTH_PT, plot_ui::MIN_PLOT_HEIGHT_PT)
                            }
                            _ => (MIN_CONTENT_WIDTH, MIN_CONTENT_HEIGHT),
                        };
                        let width =
                            (start_bounds.width + delta_x - 2.0 * REGION_PADDING).max(min_width);
                        let height =
                            (start_bounds.height + delta_y - 2.0 * REGION_PADDING).max(min_height);
                        let new_size = DocSize { width, height };
                        let old_size = self.document.worksheet.region_size(region_id);
                        if old_size != Some(new_size)
                            && self
                                .document
                                .worksheet
                                .set_region_size(region_id, Some(new_size))
                        {
                            self.structure_revision = self.structure_revision.wrapping_add(1);
                            self.sync_sheet_if_needed();
                        }
                    }
                }
            }
        }

        let pan_with_space = ui.input(|input| input.key_down(egui::Key::Space));
        if !handled_region_drag
            && self.drag_selection_anchor.is_none()
            && self.rich_drag_anchor.is_none()
            && self.marquee.is_none()
            && (response.dragged_by(egui::PointerButton::Middle)
                || (response.dragged_by(egui::PointerButton::Primary) && pan_with_space))
        {
            let delta = response.drag_delta();
            self.model.view.pan_by(delta.x, delta.y);
            self.model.view.clamp_vertically(
                canvas_rect.height(),
                document_bottom,
                canvas_rect.height() * 0.5,
            );
        }

        if response.clicked()
            && let Some(position) = response.interact_pointer_pos()
        {
            let canvas_point = Point {
                x: position.x - canvas_min.x,
                y: position.y - canvas_min.y,
            };
            let doc_point = self.model.view.screen_to_doc(canvas_point);
            let click_modifiers = ui.input(|input| {
                input
                    .events
                    .iter()
                    .rev()
                    .find_map(|event| match event {
                        egui::Event::PointerButton { modifiers, .. } => Some(*modifiers),
                        _ => None,
                    })
                    .unwrap_or(input.modifiers)
            });
            let ctrl = click_modifiers.command || click_modifiers.ctrl;
            let mut handled = false;
            let clicked_plot_field = self.plot_field_at_doc(doc_point);
            let current_plot_field = self
                .plot_field_edit
                .as_ref()
                .map(|edit| (edit.region_id, edit.field));
            if self.plot_field_edit.is_some() && clicked_plot_field != current_plot_field {
                self.finish_plot_field_edit();
            }
            if let Some((region_id, field)) = clicked_plot_field {
                if current_plot_field != Some((region_id, field)) || self.plot_field_edit.is_none()
                {
                    self.begin_plot_field_edit(region_id, field);
                }
                if let Some(region) = self.sheet.regions.iter().find(|r| r.id == region_id) {
                    self.current_page = region.page;
                }
                handled = true;
            }
            if !handled
                && response.double_clicked()
                && self.placement.is_none()
                && !self.editor.is_editing()
            {
                let hit = self.sheet.hit_test(doc_point);
                if hit.is_none()
                    && let Some((page_index, band)) = page_presentation::header_footer_hit_test(
                        &self.sheet.pages,
                        margins,
                        presentation.view_mode,
                        doc_point,
                    )
                {
                    let first_page = page_index == 0
                        && self.document.worksheet.header_footer.different_first_page;
                    self.begin_header_footer_edit_on_page(band, first_page);
                    handled = true;
                }
            }
            if !handled
                && !ctrl
                && self.placement.is_none()
                && !self.editor.is_editing()
                && let Some(page) = page_at_doc_point(&self.document.worksheet, doc_point)
            {
                let origin = self.sheet.page_origin(page);
                let local = mathcrab_document::Position {
                    x: doc_point.x - origin.x,
                    y: doc_point.y - origin.y,
                };
                if let Some(area_id) = self.sheet.layout.area_chevron_at(page, local) {
                    self.toggle_area_collapsed(area_id);
                    self.model.set_selection(Some(area_id));
                    self.current_page = page;
                    handled = true;
                }
            }
            if !handled
                && !ctrl
                && self.placement.is_none()
                && let Some(page) = page_at_doc_point(&self.document.worksheet, doc_point)
            {
                let origin = self.sheet.page_origin(page);
                let local = mathcrab_document::Position {
                    x: doc_point.x - origin.x,
                    y: doc_point.y - origin.y,
                };
                let hit = self.sheet.hit_test(doc_point);
                let hit_solve_block = hit.is_some_and(|id| {
                    self.sheet.document_region(id).is_some_and(|region| {
                        matches!(region.kind, DocumentRegionKind::SolveBlock { .. })
                    })
                });
                if hit_solve_block
                    && let Some((block_id, role)) =
                        self.sheet.layout.solve_block_band_at(page, local)
                {
                    self.begin_solve_block_band_edit(block_id, role);
                    self.current_page = page;
                    handled = true;
                }
                if !handled
                    && (hit.is_none()
                        || hit.is_some_and(|id| {
                            self.sheet.document_region(id).is_some_and(|region| {
                                matches!(region.kind, DocumentRegionKind::Area { .. })
                            })
                        }))
                    && let Some(area_id) = self.sheet.layout.area_body_at(page, local)
                {
                    let locked = self.document.worksheet.region(area_id).is_some_and(
                        |region| matches!(&region.kind, RegionKind::Area(area) if area.locked),
                    );
                    if locked {
                        self.status_notice = Some("Area is locked".to_string());
                        self.model.set_selection(Some(area_id));
                        self.current_page = page;
                        handled = true;
                    } else if response.double_clicked() {
                        if let Some(child_id) =
                            self.create_area_child_region(area_id, page, local, RegionTool::Math)
                        {
                            self.start_editing_region(child_id);
                        }
                        handled = true;
                    } else {
                        self.finish_editing();
                        self.model.clear_selection();
                        self.current_page = page;
                        self.insertion = Some(InsertionPoint {
                            page,
                            pos: snap_to_grid(&self.document.worksheet, page, local),
                            parent_area: Some(area_id),
                            parent_band: None,
                        });
                        handled = true;
                    }
                }
            }
            if !handled {
                if let Some(tool) = self.placement {
                    if let Some(page) = page_at_doc_point(&self.document.worksheet, doc_point) {
                        let origin = self.sheet.page_origin(page);
                        let pos = mathcrab_document::Position {
                            x: doc_point.x - origin.x,
                            y: doc_point.y - origin.y,
                        };
                        let snapped = snap_to_grid(&self.document.worksheet, page, pos);
                        self.create_region(tool, page, snapped);
                    } else {
                        self.status_error =
                            Some("Click inside a page to place a region".to_string());
                    }
                } else if self.editor.is_editing() {
                    let inside_active = if self.active_math_editing() {
                        self.editor
                            .active_region()
                            .and_then(|id| self.sheet.regions.iter().find(|r| r.id == id))
                            .is_some_and(|region| {
                                self.math_region_live_doc_rect(region, &shaper)
                                    .contains(doc_point)
                                    || self.sheet.region_rect(region).contains(doc_point)
                            })
                    } else {
                        self.active_region_contains_doc(doc_point)
                    };
                    if inside_active {
                        if self.active_math_editing() {
                            if let Some(region_id) = self.editor.active_region()
                                && let Some(region) =
                                    self.sheet.regions.iter().find(|r| r.id == region_id)
                            {
                                let page_origin = self.sheet.page_origin(region.page);
                                let content_origin = Point {
                                    x: page_origin.x + region.pos.x + REGION_PADDING,
                                    y: page_origin.y + region.pos.y + REGION_PADDING,
                                };
                                let local = Point {
                                    x: doc_point.x - content_origin.x,
                                    y: doc_point.y - content_origin.y,
                                };
                                let style = LayoutStyle::new(MATH_FONT_SIZE);
                                let eval_text = match &region.kind {
                                    RegionDisplayKind::Math { outcome, .. } => {
                                        self.active_eval_embedded_text(region_id, outcome.as_ref())
                                    }
                                    RegionDisplayKind::Text { .. }
                                    | RegionDisplayKind::RichText { .. }
                                    | RegionDisplayKind::Plot { .. } => None,
                                };
                                let defined_names = self.defined_names_up_to(region_id);
                                let unit_pred =
                                    |name: &str| is_unit_symbol_in_scope(name, &defined_names);
                                if let Some((_, se)) = &mut self.struct_editor {
                                    let (_, slot_map) = se.to_layout_box_with_eval_and_units(
                                        &style,
                                        &shaper,
                                        eval_text.as_deref(),
                                        Some(&unit_pred),
                                    );
                                    se.place_cursor_at_point(local, &slot_map, &shaper);
                                }
                            }
                        } else if self.active_rich_text_editing() {
                            if let Some(embedded_id) = self.pointer_rich_embedded_at(doc_point) {
                                let already_editing =
                                    self.editor.active_rich_text_editor().is_some_and(|editor| {
                                        editor.active_embedded_math_id() == Some(embedded_id)
                                    });
                                if already_editing {
                                    self.place_embedded_math_cursor_at(
                                        embedded_id,
                                        doc_point,
                                        &shaper_painter,
                                        &shaper,
                                    );
                                } else {
                                    self.commit_active_embedded_edit();
                                    let entered = self
                                        .editor
                                        .active_rich_text_editor_mut()
                                        .is_some_and(|editor| {
                                            editor.enter_embedded_math_edit_from_statement(
                                                embedded_id,
                                                false,
                                            )
                                        });
                                    if entered {
                                        self.place_embedded_math_cursor_at(
                                            embedded_id,
                                            doc_point,
                                            &shaper_painter,
                                            &shaper,
                                        );
                                    }
                                }
                                self.history.break_coalescing();
                            } else if let Some(rich_pos) = self.pointer_rich_position_at(doc_point)
                            {
                                let double_clicked = response.double_clicked();
                                let shift = ui.input(|input| input.modifiers.shift);
                                self.commit_active_embedded_edit();
                                if let Some(editor) = self.editor.active_rich_text_editor_mut() {
                                    if double_clicked {
                                        editor.select_word_at(rich_pos);
                                    } else if shift {
                                        let anchor = editor.selection().anchor;
                                        editor.set_selection(anchor, rich_pos);
                                    } else {
                                        editor.set_caret(rich_pos);
                                    }
                                }
                                self.history.break_coalescing();
                            }
                        } else if let Some(offset) = self.pointer_source_offset_at(doc_point) {
                            if response.double_clicked() {
                                self.editor.select_word_at(offset);
                            } else if ui.input(|input| input.modifiers.shift) {
                                let anchor = self
                                    .editor
                                    .active_selection()
                                    .map_or(offset, |selection| selection.anchor);
                                self.editor.set_selection(anchor, offset);
                            } else {
                                self.editor.set_caret(offset);
                            }
                            self.history.break_coalescing();
                        }
                    } else {
                        self.finish_editing();
                        let hit = self.sheet.hit_test(doc_point);
                        if let Some(id) = hit {
                            self.model.set_selection(Some(id));
                            if let Some(region) = self.sheet.regions.iter().find(|r| r.id == id) {
                                self.current_page = region.page;
                            } else if let Some(region) = self.sheet.document_region(id) {
                                self.current_page = region.page;
                            }
                            if response.double_clicked() {
                                self.enter_region_from_double_click(
                                    id,
                                    doc_point,
                                    &shaper_painter,
                                    &shaper,
                                );
                            }
                        } else {
                            self.model.clear_selection();
                            self.set_insertion_at_doc_point(doc_point);
                        }
                    }
                } else {
                    let hit = self.sheet.hit_test(doc_point);
                    if let Some(id) = hit {
                        if ctrl {
                            self.model.toggle_selection(id);
                        } else {
                            self.model.set_selection(Some(id));
                        }
                        if let Some(region) = self.sheet.regions.iter().find(|r| r.id == id) {
                            self.current_page = region.page;
                        } else if let Some(region) = self.sheet.document_region(id) {
                            self.current_page = region.page;
                        }
                        if response.double_clicked() {
                            self.enter_region_from_double_click(
                                id,
                                doc_point,
                                &shaper_painter,
                                &shaper,
                            );
                        }
                    } else {
                        if !ctrl {
                            self.model.clear_selection();
                        }
                        self.set_insertion_at_doc_point(doc_point);
                    }
                }
            }
        }
        self.flush_pending_canvas_text();
        if let Some(pointer) = pointer
            && canvas_rect.contains(pointer)
        {
            let canvas_point = Point {
                x: pointer.x - canvas_min.x,
                y: pointer.y - canvas_min.y,
            };
            let doc_point = self.model.view.screen_to_doc(canvas_point);
            self.last_pointer_doc_point = page_at_doc_point(&self.document.worksheet, doc_point)
                .map(|page| {
                    let origin = self.sheet.page_origin(page);
                    (
                        page,
                        mathcrab_document::Position {
                            x: doc_point.x - origin.x,
                            y: doc_point.y - origin.y,
                        },
                    )
                });
        } else {
            self.last_pointer_doc_point = None;
        }
        if self.editor.dirty() {
            self.document.mark_dirty();
        }
        self.sync_sheet_if_needed();

        let dark = ui.visuals().dark_mode;
        let palette = Palette::for_theme(dark);
        let painter = ui.painter_at(canvas_rect);
        let paint_shaper = EguiShaper::new(&painter, self.model.view.zoom());
        let zoom = self.model.view.zoom();
        painter.rect_filled(canvas_rect, 0.0, palette.canvas_bg);

        if let Some(region_id) = self.surrender_region_focus.take() {
            let region_focus = ui.make_persistent_id(("mathcrab-region", region_id));
            let doc_focus = ui.make_persistent_id(("mathcrab-doc-region", region_id));
            ui.memory_mut(|memory| {
                memory.surrender_focus(region_focus);
                memory.surrender_focus(doc_focus);
            });
        }
        let focused_at_start = ui.memory(|memory| memory.focused());
        let pending_focus_id = self.pending_region_focus;
        let mut focused_region_start: Option<u64> = None;
        let dragging = self.region_drag.is_some()
            || self.resize_drag.is_some()
            || self.drag_selection_anchor.is_some()
            || self.marquee.is_some();
        let hovered_region = pointer
            .filter(|pointer| canvas_rect.contains(*pointer) && !dragging)
            .and_then(|pointer| {
                let canvas_point = Point {
                    x: pointer.x - canvas_min.x,
                    y: pointer.y - canvas_min.y,
                };
                self.sheet
                    .hit_test(self.model.view.screen_to_doc(canvas_point))
            });

        let mode = presentation.view_mode;
        let grid_size = presentation.grid_size;
        let show_page_frame = presentation.show_page_frame;
        let total_pages = self.sheet.pages.len().max(1);

        // Page backgrounds, Draft View printable boundary/gutter, page frames,
        // resolved headers/footers and page-number labels.
        for page in &self.sheet.pages {
            let screen = doc_rect_to_screen(&self.model.view, page.rect(), canvas_min);
            if !screen.intersects(canvas_rect) {
                continue;
            }
            let geometry = page_presentation::page_visual_geometry(page, margins, mode);
            match mode {
                PageViewMode::Page => {
                    painter.add(
                        egui::Shadow {
                            offset: [0, 3],
                            blur: 14,
                            spread: 0,
                            color: palette.page_shadow,
                        }
                        .as_shape(screen, 2.0),
                    );
                    painter.rect_filled(screen, 2.0, palette.page);
                }
                PageViewMode::Draft => {
                    painter.rect_filled(screen, 0.0, palette.page);
                }
            }
            let content = geometry.printable_rect;
            if self.preferences.show_grid {
                paint_page_grid(
                    &painter.with_clip_rect(screen.intersect(canvas_rect)),
                    &self.model.view,
                    page.origin,
                    content,
                    canvas_min,
                    palette,
                    grid_size,
                );
            }
            let margin_screen = doc_rect_to_screen(&self.model.view, content, canvas_min);
            if mode == PageViewMode::Draft {
                if let Some(gutter) = geometry.gutter_rect {
                    let gutter_screen = doc_rect_to_screen(&self.model.view, gutter, canvas_min);
                    painter.rect_filled(gutter_screen, 0.0, palette.draft_gutter);
                    let dashed = (4.0 * zoom).clamp(2.0, 8.0);
                    paint_dashed_rect(
                        &painter,
                        margin_screen,
                        Stroke::new(1.0, palette.selection_border),
                        dashed,
                    );
                    painter.text(
                        Pos2::new(gutter_screen.left() + 2.0, gutter_screen.top() + 8.0),
                        egui::Align2::LEFT_TOP,
                        "Non-\nprintable",
                        FontId::proportional((8.0 * zoom).max(6.0)),
                        palette.page_border,
                    );
                }
            } else if margin_screen.width() > 2.0 && margin_screen.height() > 2.0 {
                painter.rect_stroke(
                    margin_screen,
                    0.0,
                    Stroke::new(1.0, palette.grid_major),
                    StrokeKind::Inside,
                );
            }
            if show_page_frame {
                painter.rect_stroke(
                    screen,
                    2.0,
                    Stroke::new(1.8, palette.accent_text),
                    StrokeKind::Inside,
                );
                if margin_screen.width() > 2.0 && margin_screen.height() > 2.0 {
                    painter.rect_stroke(
                        margin_screen,
                        0.0,
                        Stroke::new(1.0, palette.accent_text),
                        StrokeKind::Inside,
                    );
                }
            } else {
                painter.rect_stroke(
                    screen,
                    if mode == PageViewMode::Page { 2.0 } else { 0.0 },
                    Stroke::new(1.0, palette.page_border),
                    StrokeKind::Inside,
                );
            }
            let label_pos = Pos2::new(screen.min.x + 6.0, screen.min.y + 4.0);
            let label_font = FontId::proportional((10.0 * zoom).max(7.0));
            painter.text(
                label_pos,
                egui::Align2::LEFT_TOP,
                format!("Page {}", page.index + 1),
                label_font,
                palette.page_border,
            );

            let field_context = HeaderFooterContext::new(
                &self.document.worksheet.header_footer,
                page.index,
                total_pages,
                header_file_name.clone(),
                header_file_path.clone(),
                saved_date.clone(),
            );
            let header_items = page_presentation::resolve_header_footer_items(
                page_presentation::header_items_for_page(
                    &self.document.worksheet.header_footer,
                    page.index,
                ),
                &field_context,
            );
            paint_header_footer_items(
                &painter,
                &self.model.view,
                canvas_min,
                &geometry.header_band,
                &header_items,
                true,
                margins.left,
                &paint_shaper,
                palette,
            );
            let footer_items = page_presentation::resolve_header_footer_items(
                page_presentation::footer_items_for_page(
                    &self.document.worksheet.header_footer,
                    page.index,
                ),
                &field_context,
            );
            paint_header_footer_items(
                &painter,
                &self.model.view,
                canvas_min,
                &geometry.footer_band,
                &footer_items,
                false,
                margins.left,
                &paint_shaper,
                palette,
            );
            if let Some(editor) = &self.header_footer_editor {
                let band_rect = if editor.band.is_header() {
                    geometry.header_band
                } else {
                    geometry.footer_band
                };
                let band_screen = doc_rect_to_screen(&self.model.view, band_rect, canvas_min);
                painter.rect_filled(band_screen, 0.0, palette.selection_fill);
                paint_dashed_rect(
                    &painter,
                    band_screen,
                    Stroke::new(1.5, palette.selection_border),
                    (4.0 * zoom).clamp(2.0, 8.0),
                );
            }
        }

        // Document regions (areas, images, input tables, solve blocks, page
        // breaks, include worksheets and interactive input controls) painted
        // behind math/text content.
        let mut control_changes: Vec<ControlChange> = Vec::new();
        for region in &self.sheet.document_regions {
            let doc_rect = self.sheet.document_region_rect(region);
            let screen = doc_rect_to_screen(&self.model.view, doc_rect, canvas_min);
            let selected = self.is_region_selected(region.id);
            let disabled = self.sheet.disabled.contains(&region.id);
            let show_border = document_regions::find_region(&self.document.worksheet, region.id)
                .is_some_and(|region| region.show_border);
            if screen.intersects(canvas_rect) {
                let clip = screen.intersect(canvas_rect);
                if clip.is_positive() {
                    let region_painter = painter.with_clip_rect(clip);
                    paint_document_region(
                        &region_painter,
                        region,
                        doc_rect,
                        canvas_min,
                        &self.model.view,
                        palette,
                        &image_textures,
                        disabled,
                        &self.sheet.layout,
                        self.insertion
                            .and_then(|point| point.parent_band)
                            .filter(|(block, _)| *block == region.id)
                            .map(|(_, role)| role),
                    );
                }
                let persistent_border =
                    show_border && !matches!(region.kind, DocumentRegionKind::Area { .. });
                if selected {
                    painter.rect_stroke(
                        screen,
                        2.0,
                        Stroke::new(1.5, palette.selection_border),
                        StrokeKind::Inside,
                    );
                } else if hovered_region == Some(region.id) || persistent_border {
                    painter.rect_stroke(
                        screen,
                        2.0,
                        Stroke::new(1.0, palette.region_border),
                        StrokeKind::Inside,
                    );
                }
            }
            let accessibility_id = ui.make_persistent_id(("mathcrab-doc-region", region.id));
            if focused_at_start == Some(accessibility_id) {
                focused_region_start = Some(region.id);
            }
            let region_response = ui.interact(
                screen,
                accessibility_id,
                egui::Sense::focusable_noninteractive(),
            );
            let mut info = egui::WidgetInfo::new(egui::accesskit::Role::Button);
            info.label = Some(region.accessible_label());
            info.current_text_value = Some(region.accessible_label());
            info.selected = Some(selected);
            region_response.widget_info(|| info.clone());
            ui.ctx().accesskit_node_builder(accessibility_id, |node| {
                node.set_description(if disabled {
                    "Document region; disabled from calculation."
                } else {
                    "Document region on the worksheet."
                });
            });
            if pending_focus_id == Some(region.id) {
                region_response.request_focus();
            }
            if let DocumentRegionKind::Control { control, error } = &region.kind
                && screen.intersects(canvas_rect)
            {
                let clip = screen.intersect(canvas_rect);
                if clip.is_positive() {
                    render_control_region(
                        ui,
                        region.id,
                        control,
                        error.as_deref(),
                        screen,
                        clip,
                        disabled,
                        &mut control_changes,
                    );
                }
            }
        }
        let pointer_down = ui.input(|input| input.pointer.primary_down());
        self.apply_control_changes(control_changes, pointer_down);
        if let Some(marquee) = self.marquee {
            let rect = DocRect::new(
                marquee.start_doc.x.min(marquee.current_doc.x),
                marquee.start_doc.y.min(marquee.current_doc.y),
                (marquee.start_doc.x - marquee.current_doc.x).abs(),
                (marquee.start_doc.y - marquee.current_doc.y).abs(),
            );
            let screen = doc_rect_to_screen(&self.model.view, rect, canvas_min);
            painter.rect_filled(screen, 0.0, palette.selection_fill);
            painter.rect_stroke(
                screen,
                0.0,
                Stroke::new(1.0, palette.selection_border),
                StrokeKind::Inside,
            );
        }

        // Regions: background, clipped content, handle, then accessibility node.
        let plot_hover_now: Option<(u64, PlotHover)> = if self.plot_crosshair {
            pointer
                .filter(|pointer| canvas_rect.contains(*pointer) && !dragging)
                .and_then(|pointer| {
                    let canvas_point = Point {
                        x: pointer.x - canvas_min.x,
                        y: pointer.y - canvas_min.y,
                    };
                    let doc_point = self.model.view.screen_to_doc(canvas_point);
                    let hit = self.sheet.hit_test(doc_point)?;
                    let region = self.sheet.regions.iter().find(|r| r.id == hit)?;
                    let RegionDisplayKind::Plot { render, .. } = &region.kind else {
                        return None;
                    };
                    let page_origin = self.sheet.page_origin(region.page);
                    let content_origin = Point {
                        x: page_origin.x + region.pos.x + REGION_PADDING,
                        y: page_origin.y + region.pos.y + REGION_PADDING,
                    };
                    let local = Point {
                        x: doc_point.x - content_origin.x,
                        y: doc_point.y - content_origin.y,
                    };
                    plot_ui::hover_plot(render, local).map(|hover| (region.id, hover))
                })
        } else {
            None
        };
        for region in &self.sheet.regions {
            let doc_rect = if matches!(region.kind, RegionDisplayKind::Math { .. }) {
                self.math_region_live_doc_rect(region, &paint_shaper)
            } else {
                self.sheet.region_rect(region)
            };
            let screen = doc_rect_to_screen(&self.model.view, doc_rect, canvas_min);
            let selected = self.is_region_selected(region.id);
            let disabled = self.sheet.disabled.contains(&region.id);
            let show_border = document_regions::find_region(&self.document.worksheet, region.id)
                .is_some_and(|region| region.show_border);
            let editing_region = self.editor.active_region() == Some(region.id);
            let is_math = matches!(region.kind, RegionDisplayKind::Math { .. });
            let error_message = region_error_message(region);
            let accessibility_id = ui.make_persistent_id(("mathcrab-region", region.id));
            let region_has_focus = focused_at_start == Some(accessibility_id);
            if region_has_focus {
                focused_region_start = Some(region.id);
            }
            if screen.intersects(canvas_rect) {
                // Regions are borderless at rest, like text on paper; an
                // outline appears on hover, selection and while editing.
                if selected && !editing_region {
                    painter.rect_filled(screen, 2.0, palette.selection_fill);
                }
                let outline = if editing_region && is_math {
                    Some((palette.active_math_border, 1.5))
                } else if selected || editing_region {
                    Some((palette.selection_border, 1.0))
                } else if hovered_region == Some(region.id) || show_border {
                    Some((palette.region_border, 1.0))
                } else {
                    None
                };
                if let Some((color, width)) = outline {
                    painter.rect_stroke(screen, 2.0, Stroke::new(width, color), StrokeKind::Inside);
                }
                if error_message.is_some() {
                    painter.rect_stroke(
                        screen,
                        2.0,
                        Stroke::new(1.5, palette.error),
                        StrokeKind::Inside,
                    );
                }
                if region_has_focus && !editing_region {
                    painter.rect_stroke(
                        screen.expand(2.0),
                        4.0,
                        Stroke::new(2.5, palette.focus),
                        StrokeKind::Outside,
                    );
                }

                let clip = screen.intersect(canvas_rect);
                if clip.is_positive() {
                    let region_painter = painter.with_clip_rect(clip);
                    let region_hover = plot_hover_now
                        .as_ref()
                        .filter(|(id, _)| *id == region.id)
                        .map(|(_, hover)| hover);
                    self.paint_region(
                        &region_painter,
                        region,
                        canvas_min,
                        palette,
                        &paint_shaper,
                        disabled,
                        region_hover,
                        selected,
                    );
                    self.paint_find_highlights(
                        &region_painter,
                        region,
                        canvas_min,
                        palette,
                        &paint_shaper,
                    );
                }

                if selected && !editing_region {
                    let handle_doc = resize_handle_doc_rect(doc_rect);
                    let handle_screen =
                        doc_rect_to_screen(&self.model.view, handle_doc, canvas_min);
                    painter.rect_filled(handle_screen, 1.0, palette.page);
                    painter.rect_stroke(
                        handle_screen,
                        1.0,
                        Stroke::new(1.5, palette.selection_border),
                        StrokeKind::Inside,
                    );
                }
            }

            // Keep every region in the accessibility tree even when off-screen
            // so screen readers and tests can enumerate the whole worksheet.
            let region_response = ui.interact(
                screen,
                accessibility_id,
                egui::Sense::focusable_noninteractive(),
            );
            let (label, value, role, editing) = match &region.kind {
                RegionDisplayKind::Math {
                    source,
                    outcome,
                    parse_error,
                    editing,
                    ..
                } => {
                    let mut value = if source.trim().is_empty() {
                        "(empty math region)".to_string()
                    } else {
                        source.clone()
                    };
                    if disabled {
                        value.push_str("\n(disabled)");
                    }
                    if let Some(diagnostic) = parse_error {
                        value.push_str(&format!("\n{diagnostic}"));
                    }
                    if let Some(outcome) = outcome {
                        value.push_str(&format!("\n{}", outcome.display_text()));
                    }
                    let role = if *editing {
                        egui::accesskit::Role::MultilineTextInput
                    } else {
                        egui::accesskit::Role::Button
                    };
                    (region.accessible_label(), value, role, *editing)
                }
                RegionDisplayKind::Text { text, editing } => {
                    let role = if *editing {
                        egui::accesskit::Role::MultilineTextInput
                    } else {
                        egui::accesskit::Role::Button
                    };
                    (region.accessible_label(), text.clone(), role, *editing)
                }
                RegionDisplayKind::RichText {
                    document, editing, ..
                } => {
                    let role = if *editing {
                        egui::accesskit::Role::MultilineTextInput
                    } else {
                        egui::accesskit::Role::Button
                    };
                    (
                        region.accessible_label(),
                        document.plain_text(),
                        role,
                        *editing,
                    )
                }
                RegionDisplayKind::Plot { plot, render } => {
                    let editing = self
                        .plot_field_edit
                        .as_ref()
                        .is_some_and(|edit| edit.region_id == region.id);
                    let value = if let Some(error) = &render.error {
                        format!("error: {error}")
                    } else {
                        let expressions: Vec<&str> = plot
                            .plot
                            .traces
                            .iter()
                            .filter_map(|trace| match plot.plot.kind {
                                PlotKind::Xy => trace
                                    .y_expr
                                    .as_deref()
                                    .filter(|expression| !expression.trim().is_empty()),
                                PlotKind::Polar => trace
                                    .r_expr
                                    .as_deref()
                                    .filter(|expression| !expression.trim().is_empty()),
                                PlotKind::Contour | PlotKind::Plot3D => trace
                                    .data_expr
                                    .as_deref()
                                    .filter(|expression| !expression.trim().is_empty()),
                            })
                            .collect();
                        expressions.join(", ")
                    };
                    let role = if editing {
                        egui::accesskit::Role::MultilineTextInput
                    } else {
                        egui::accesskit::Role::Button
                    };
                    (region.accessible_label(), value, role, editing)
                }
            };
            let mut info = egui::WidgetInfo::new(role);
            info.label = Some(label);
            info.current_text_value = Some(value);
            info.selected = Some(selected);
            if editing {
                info.hint_text = Some(
                    "Editing region source. Type to edit, Esc leaves edit mode, Tab is locked while editing."
                        .into(),
                );
            }
            region_response.widget_info(|| info.clone());
            let mut description = region_accessibility_description(region, selected, editing);
            if let Some(error) = &error_message {
                description.push_str(&format!(" Error: {error}"));
            }
            ui.ctx().accesskit_node_builder(accessibility_id, |node| {
                node.set_description(description);
            });
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    accessibility_id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        tab: editing,
                        escape: true,
                    },
                );
            });
            let region_response = if let Some(error) = error_message {
                region_response.on_hover_ui(|ui| {
                    ui.set_max_width(420.0);
                    ui.label(egui::RichText::new("Region error").strong());
                    ui.label(error);
                })
            } else {
                region_response
            };
            // An open Ribbon list may have its own search field to type in.
            let focus_is_elsewhere = self.any_dialog_open()
                || (self.find_open && self.find_field_focused)
                || egui::Popup::is_any_open(ui.ctx());
            if !focus_is_elsewhere && (editing || pending_focus_id == Some(region.id)) {
                region_response.request_focus();
            }
        }
        self.plot_hover = plot_hover_now;
        self.paint_current_error_strip(&painter, canvas_min, palette, &paint_shaper);
        if let Some(point) = self.insertion_point() {
            let origin = self.sheet.page_origin(point.page);
            let rect = DocRect::new(
                origin.x + point.pos.x,
                origin.y + point.pos.y,
                INSERTION_BOX.width,
                INSERTION_BOX.height,
            );
            let screen = doc_rect_to_screen(&self.model.view, rect, canvas_min);
            if screen.intersects(canvas_rect) {
                paint_dashed_rect(
                    &painter,
                    screen,
                    Stroke::new(1.0, palette.selection_border),
                    (4.0 * self.model.view.zoom()).clamp(2.0, 8.0),
                );
            }
        }
        // Empty page space reads as "click to place": crosshair cursor.
        if hovered_region.is_none()
            && !dragging
            && !self.editor.is_editing()
            && let Some(pointer) = pointer
            && canvas_rect.contains(pointer)
        {
            let doc_point = self.model.view.screen_to_doc(Point {
                x: pointer.x - canvas_min.x,
                y: pointer.y - canvas_min.y,
            });
            if page_at_doc_point(&self.document.worksheet, doc_point).is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
        }
        // Live symbolic keyword autocomplete while the `→` keyword slot is
        // active. Suggestions come from the Mathcad keyword/modifier catalog
        // and match the typed prefix case-insensitively.
        if let Some((region_id, se)) = self.struct_editor.as_ref()
            && self.editor.active_region() == Some(*region_id)
            && let Some(prefix) = se.symbolic_keyword_prefix()
        {
            let prefix = prefix.to_string();
            let show = prefix.trim().is_empty() || !is_known_symbolic_name(prefix.trim());
            if show {
                let suggestions = symbolic_keyword_suggestions(&prefix);
                if !suggestions.is_empty()
                    && let Some(region) = self.sheet.regions.iter().find(|r| r.id == *region_id)
                {
                    let doc_rect = self.math_region_live_doc_rect(region, &paint_shaper);
                    let screen = doc_rect_to_screen(&self.model.view, doc_rect, canvas_min);
                    let anchor = Pos2::new(screen.min.x, screen.max.y + 4.0);
                    let mut chosen: Option<&'static str> = None;
                    egui::Area::new(egui::Id::unique("mathcrab-symbolic-keyword-suggestions"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(anchor)
                        .show(ui.ctx(), |ui| {
                            egui::Frame::popup(ui.style()).show(ui, |ui| {
                                ui.set_max_width(520.0);
                                ui.label(
                                    egui::RichText::new("Symbolic keywords & modifiers")
                                        .strong()
                                        .small(),
                                );
                                ui.horizontal_wrapped(|ui| {
                                    for item in &suggestions {
                                        if ui
                                            .button(item.name)
                                            .on_hover_text(item.description)
                                            .clicked()
                                        {
                                            chosen = Some(item.name);
                                        }
                                    }
                                });
                            });
                        });
                    if let Some(name) = chosen {
                        self.apply_math_action(MathEditAction::AddSymbolicKeyword(name));
                    }
                }
            }
        }
        if pending_focus_id.is_some() {
            self.pending_region_focus = None;
        }
        if focused_region_start != self.last_focused_region {
            if let Some(region_id) = focused_region_start {
                if self.model.selected_region != Some(region_id) {
                    self.model.set_selection(Some(region_id));
                }
                if let Some(region) = self
                    .sheet
                    .regions
                    .iter()
                    .find(|region| region.id == region_id)
                {
                    if self.current_page != region.page {
                        self.current_page = region.page;
                    }
                } else if let Some(region) = self.sheet.document_region(region_id)
                    && self.current_page != region.page
                {
                    self.current_page = region.page;
                }
            }
            self.last_focused_region = focused_region_start;
        }
        let focused_now = ui.memory(|memory| memory.focused());
        let region_focused_now =
            focused_now.is_some_and(|focused_id| {
                self.sheet.regions.iter().any(|region| {
                    ui.make_persistent_id(("mathcrab-region", region.id)) == focused_id
                }) || self.sheet.document_regions.iter().any(|region| {
                    ui.make_persistent_id(("mathcrab-doc-region", region.id)) == focused_id
                })
            });
        self.focus_is_canvas =
            focused_now.is_none() || focused_now == Some(response.id) || region_focused_now;
        if response.has_focus() {
            painter.rect_stroke(
                canvas_rect.shrink(1.5),
                2.0,
                Stroke::new(2.5, palette.focus),
                StrokeKind::Inside,
            );
        }
    }

    /// When editing an `Evaluate` region in [`StructEditor`], return the inline
    /// result string to embed directly between `=` and the trailing `unit_slot`
    /// so the unit conversion placeholder sits cleanly to the right of the
    /// evaluated value with zero overlap.
    fn active_eval_embedded_text(
        &self,
        region_id: u64,
        outcome: Option<&crate::domain::EvalOutcome>,
    ) -> Option<String> {
        let (active_id, se) = self.struct_editor.as_ref()?;
        if *active_id != region_id || self.editor.active_region() != Some(region_id) {
            return None;
        }
        let is_symbolic = matches!(se.stmt(), MathEditStmt::SymbolicEval { .. });
        if !is_symbolic && !matches!(se.stmt(), MathEditStmt::Evaluate { .. }) {
            return None;
        }
        let outcome = outcome?;
        if outcome.placement() != ResultPlacement::Inline {
            return None;
        }
        let raw = outcome.sheet_text();
        let val_str = raw.strip_prefix("= ").unwrap_or(&raw).trim();
        if is_symbolic {
            return Some(val_str.to_string());
        }
        if let Some(unit) = se.unit_slot_source() {
            let unit = unit.trim();
            if !unit.is_empty() {
                let suffix = format!(" {unit}");
                if let Some(stripped) = val_str.strip_suffix(&suffix) {
                    return Some(stripped.to_string());
                }
            }
        }
        Some(val_str.to_string())
    }

    fn math_region_live_layout(
        &self,
        region: &RegionDisplay,
        shaper: &EguiShaper<'_>,
        defined_names: &HashSet<String>,
    ) -> Option<(mathcrab_render::LayoutBox, Option<SlotMap>, bool)> {
        let style = LayoutStyle::new(MATH_FONT_SIZE);
        if let Some((active_id, se)) = &self.struct_editor
            && *active_id == region.id
            && self.editor.active_region() == Some(region.id)
        {
            let unit_pred = |name: &str| is_unit_symbol_in_scope(name, defined_names);
            let (eval_layout, eval_text, result_included) = match &region.kind {
                RegionDisplayKind::Math {
                    outcome,
                    result_matrix,
                    ..
                } => {
                    let is_evaluate = matches!(se.stmt(), MathEditStmt::Evaluate { .. });
                    let is_symbolic = matches!(se.stmt(), MathEditStmt::SymbolicEval { .. });
                    if is_evaluate {
                        if let Some(outcome) = outcome.as_ref() {
                            let unit_slot = se.unit_slot_source();
                            let layout = display_result_layout(
                                outcome,
                                result_matrix.as_ref(),
                                unit_slot.as_deref(),
                                &style,
                                shaper,
                            );
                            let included = layout.is_some();
                            (layout, None, included)
                        } else {
                            (None, None, false)
                        }
                    } else if is_symbolic {
                        let text = self.active_eval_embedded_text(region.id, outcome.as_ref());
                        let included = text.is_some();
                        (None, text, included)
                    } else {
                        (None, None, false)
                    }
                }
                RegionDisplayKind::Text { .. }
                | RegionDisplayKind::RichText { .. }
                | RegionDisplayKind::Plot { .. } => (None, None, false),
            };
            let (layout_box, slot_map) = se.to_layout_box_with_eval_layout_and_units(
                &style,
                shaper,
                eval_layout.as_ref(),
                eval_text.as_deref(),
                Some(&unit_pred),
            );
            return Some((layout_box, Some(slot_map), result_included));
        }
        let RegionDisplayKind::Math {
            source,
            outcome,
            result_matrix,
            ..
        } = &region.kind
        else {
            return None;
        };
        let unit_pred = |name: &str| is_unit_symbol_in_scope(name, defined_names);
        let synthetic_source = self
            .editor
            .region_source_is_synthetic(region.id)
            .unwrap_or(true);
        if !synthetic_source && let Ok(se) = StructEditor::from_source(source) {
            let mut eval_layout: Option<mathcrab_render::LayoutBox> = None;
            let mut eval_text: Option<String> = None;
            let mut included = false;
            if matches!(se.stmt(), MathEditStmt::Evaluate { .. }) {
                if let Some(outcome) = outcome.as_ref()
                    && let Some(layout) =
                        display_result_layout(outcome, result_matrix.as_ref(), None, &style, shaper)
                {
                    eval_layout = Some(layout);
                    included = true;
                }
            } else if matches!(se.stmt(), MathEditStmt::SymbolicEval { .. })
                && let Some(outcome) = outcome.as_ref()
                && outcome.placement() == ResultPlacement::Inline
            {
                let raw = outcome.sheet_text();
                let text = raw.strip_prefix("= ").unwrap_or(&raw).trim().to_string();
                if !text.is_empty() {
                    eval_text = Some(text);
                    included = true;
                }
            }
            let (layout_box, _) = se.to_layout_box_with_eval_layout_and_units(
                &style,
                shaper,
                eval_layout.as_ref(),
                eval_text.as_deref(),
                Some(&unit_pred),
            );
            return Some((layout_box, None, included));
        }
        if synthetic_source
            && matches!(
                &region.kind,
                RegionDisplayKind::Math {
                    result_embedded: true,
                    ..
                }
            )
        {
            return None;
        }
        if let Some(ParseState::Invalid(_)) = self.editor.region_parse_state(region.id)
            && let Some(se) = StructEditor::from_incomplete_source(source)
        {
            let (layout_box, _) = se.to_layout_box_with_eval_layout_and_units(
                &style,
                shaper,
                None,
                None,
                Some(&unit_pred),
            );
            return Some((layout_box, None, false));
        }
        let stmt = match self.editor.region_parse_state(region.id) {
            Some(ParseState::Valid(stmt)) => Some(stmt),
            Some(ParseState::Empty) => None,
            Some(ParseState::Invalid(_)) => {
                if let Some(se) = StructEditor::from_incomplete_source(source) {
                    let (layout_box, _) = se.to_layout_box_with_eval_layout_and_units(
                        &style,
                        shaper,
                        None,
                        None,
                        Some(&unit_pred),
                    );
                    return Some((layout_box, None, false));
                }
                None
            }
            None => self
                .document
                .worksheet
                .region(region.id)
                .and_then(|r| match &r.kind {
                    mathcrab_document::RegionKind::Math(stmt) => Some(stmt),
                    mathcrab_document::RegionKind::Text(_) => None,
                    _ => None,
                }),
        }?;
        let opts = LayoutOptions::with_unit_predicate(&unit_pred);
        let base_layout = layout_statement_with_options(stmt, &style, shaper, opts);
        Some((base_layout, None, false))
    }

    /// Paint the full message of the active or selected failing region on a
    /// strip directly beneath it. Other failing regions keep only their red
    /// outline and hover tooltip, so messages never collide with neighbours.
    fn paint_current_error_strip(
        &self,
        painter: &egui::Painter,
        canvas_min: Pos2,
        palette: Palette,
        shaper: &EguiShaper<'_>,
    ) {
        let current = self.editor.active_region().or(self.model.selected_region);
        let Some(region) = current.and_then(|id| self.sheet.regions.iter().find(|r| r.id == id))
        else {
            return;
        };
        // An unfinished expression is not an error yet.
        let unfinished = self.struct_editor.as_ref().is_some_and(|(id, se)| {
            *id == region.id && self.editor.active_region() == Some(*id) && se.has_placeholders()
        });
        if unfinished {
            return;
        }
        let Some(message) = region_error_message(region) else {
            return;
        };
        let zoom = self.model.view.zoom();
        let doc_rect = self.math_region_live_doc_rect(region, shaper);
        let screen = doc_rect_to_screen(&self.model.view, doc_rect, canvas_min);
        let pad = Vec2::new(6.0, 3.0) * zoom;
        let mut job = LayoutJob::simple(
            message,
            FontId::proportional((ERROR_STRIP_FONT_SIZE * zoom).max(9.0)),
            palette.error,
            (ERROR_STRIP_WRAP_PT * zoom).max(screen.width()) - 2.0 * pad.x,
        );
        job.wrap.max_rows = 6;
        let galley = painter.layout_job(job);
        let strip = egui::Rect::from_min_size(
            Pos2::new(screen.min.x, screen.max.y + 1.0),
            Vec2::new(
                (galley.size().x + 2.0 * pad.x).max(screen.width()),
                galley.size().y + 2.0 * pad.y,
            ),
        );
        painter.rect_filled(strip, 2.0, palette.error_fill);
        painter.galley(strip.min + pad, galley, palette.error);
    }

    fn inline_result_text(&self, region_id: u64, outcome: &crate::domain::EvalOutcome) -> String {
        let raw = outcome.sheet_text();
        if let Some((active_id, se)) = &self.struct_editor
            && *active_id == region_id
            && self.editor.active_region() == Some(region_id)
            && matches!(se.stmt(), MathEditStmt::Evaluate { .. })
        {
            return raw.strip_prefix("= ").unwrap_or(&raw).to_string();
        }
        raw
    }

    fn math_region_live_doc_rect(
        &self,
        region: &RegionDisplay,
        shaper: &EguiShaper<'_>,
    ) -> DocRect {
        let page_origin = self.sheet.page_origin(region.page);
        let RegionDisplayKind::Math {
            outcome,
            result_matrix,
            result_embedded,
            ..
        } = &region.kind
        else {
            return self.sheet.region_rect(region);
        };
        let defined = self.defined_names_up_to(region.id);
        let Some((layout_box, _, eval_embedded)) =
            self.math_region_live_layout(region, shaper, &defined)
        else {
            return self.sheet.region_rect(region);
        };
        let mut content_w = layout_box.width().0.max(0.0);
        let mut content_h = layout_box.height().0.max(MATH_FONT_SIZE);
        let baseline = layout_box.baseline().0.max(MATH_FONT_SIZE * 0.8);
        if let Some(outcome) = outcome
            && outcome.placement() == ResultPlacement::Inline
        {
            if !eval_embedded && !*result_embedded {
                if let Some(grid) = result_matrix {
                    let grid_style = LayoutStyle::new(MATH_FONT_SIZE);
                    let grid_layout = grid.to_layout(&grid_style, shaper);
                    let combined = layout_equals_result(grid_layout, &grid_style, shaper);
                    content_w =
                        content_w.max(layout_box.width().0 + RESULT_GAP + combined.width().0);
                    content_h =
                        content_h.max(combined.height().0.max(baseline + MATH_FONT_SIZE * 0.25));
                } else {
                    let result_text = self.inline_result_text(region.id, outcome);
                    let result_w = shaper.measure_width(&result_text, MATH_FONT_SIZE);
                    content_w = content_w.max(layout_box.width().0 + RESULT_GAP + result_w);
                }
            }
            content_h = content_h.max(baseline + MATH_FONT_SIZE * 0.25);
        }
        let explicit = self.document.worksheet.region_size(region.id);
        let explicit_w = explicit.map_or(0.0, |s| s.width.max(0.0));
        let explicit_h = explicit.map_or(0.0, |s| s.height.max(0.0));
        let width = (content_w.max(explicit_w) + 2.0 * REGION_PADDING).max(24.0);
        let height = (content_h.max(explicit_h) + 2.0 * REGION_PADDING).max(20.0);
        DocRect::new(
            page_origin.x + region.pos.x,
            page_origin.y + region.pos.y,
            width,
            height,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_region(
        &self,
        painter: &egui::Painter,
        region: &RegionDisplay,
        canvas_min: Pos2,
        palette: Palette,
        shaper: &EguiShaper<'_>,
        disabled: bool,
        hover: Option<&PlotHover>,
        selected: bool,
    ) {
        let zoom = self.model.view.zoom();
        match &region.kind {
            RegionDisplayKind::Math {
                layout,
                outcome,
                parse_error,
                editing,
                result_matrix,
                result_embedded,
                ..
            } => {
                let page_origin = self.sheet.page_origin(region.page);
                let content_origin = Point {
                    x: page_origin.x + region.pos.x + REGION_PADDING,
                    y: page_origin.y + region.pos.y + REGION_PADDING,
                };
                let style = LayoutStyle::new(MATH_FONT_SIZE);
                let active_struct = self
                    .struct_editor
                    .as_ref()
                    .filter(|(id, _)| *editing && *id == region.id)
                    .map(|(_, se)| se);
                let suppress_parse_error =
                    active_struct.is_some_and(StructEditor::has_placeholders);

                let defined_names = self.defined_names_up_to(region.id);
                let unit_pred = |name: &str| is_unit_symbol_in_scope(name, &defined_names);
                let (expr_width, expr_baseline, slot_map, eval_embedded) =
                    if let Some((layout_box, slot_map, eval_embedded)) =
                        self.math_region_live_layout(region, shaper, &defined_names)
                    {
                        // Paint structural selection highlight behind the selected sub-expression.
                        if let (Some(se), Some(smap)) = (active_struct, &slot_map)
                            && se.cursor().has_selection()
                            && let Some(sel_rect) = smap.rect_for(&se.selected_path())
                        {
                            let screen = local_rect_to_screen(
                                &self.model.view,
                                sel_rect,
                                content_origin,
                                canvas_min,
                            );
                            painter.rect_filled(screen, 2.0, palette.struct_selection_fill);
                        }

                        let ops = layout_to_draw_ops(&layout_box, content_origin);
                        let override_color = if disabled {
                            Some(palette.disabled_ink)
                        } else if !suppress_parse_error && parse_error.is_some() {
                            Some(palette.stale_ink)
                        } else {
                            None
                        };
                        paint_draw_ops(
                            painter,
                            canvas_min,
                            &self.model.view,
                            &ops,
                            palette,
                            DrawOpPaintStyle {
                                override_color,
                                is_unit: &unit_pred,
                                embedded_eval: None,
                            },
                        );
                        (
                            layout_box.width().0.max(0.0),
                            layout_box.baseline().0.max(MATH_FONT_SIZE * 0.8),
                            slot_map,
                            eval_embedded,
                        )
                    } else {
                        let ops = math_layout_to_draw_ops(layout, &style, content_origin);
                        let override_color = if disabled {
                            Some(palette.disabled_ink)
                        } else if parse_error.is_some() {
                            Some(palette.stale_ink)
                        } else {
                            None
                        };
                        paint_draw_ops(
                            painter,
                            canvas_min,
                            &self.model.view,
                            &ops,
                            palette,
                            DrawOpPaintStyle {
                                override_color,
                                is_unit: &unit_pred,
                                embedded_eval: None,
                            },
                        );
                        (
                            layout.content_width(&style),
                            layout.baseline().max(MATH_FONT_SIZE * 0.8),
                            None,
                            false,
                        )
                    };

                // Paint ONE crisp structural caret (and IME preedit if any) directly on the 2D layout.
                if let (Some(se), Some(smap)) = (active_struct, &slot_map)
                    && let Some(caret) = se.caret_rect(smap, shaper, 1.5)
                {
                    let caret_top = doc_point_to_screen(
                        &self.model.view,
                        Point {
                            x: content_origin.x + caret.x,
                            y: content_origin.y + caret.y,
                        },
                        canvas_min,
                    );
                    let caret_bottom = doc_point_to_screen(
                        &self.model.view,
                        Point {
                            x: content_origin.x + caret.x,
                            y: content_origin.y + caret.bottom(),
                        },
                        canvas_min,
                    );
                    painter.line_segment(
                        [caret_top, caret_bottom],
                        Stroke::new((1.5 * zoom).max(1.0), palette.caret),
                    );

                    let preedit = self.editor.ime_preedit();
                    if !preedit.is_empty() {
                        let preedit_size = (MATH_FONT_SIZE * zoom).max(1.0);
                        painter.text(
                            caret_top,
                            egui::Align2::LEFT_TOP,
                            preedit,
                            FontId::proportional(preedit_size),
                            palette.result,
                        );
                        let preedit_w = shaper.measure_width(preedit, MATH_FONT_SIZE) * zoom;
                        let underline_y = caret_top.y + preedit_size * 1.15;
                        painter.line_segment(
                            [
                                Pos2::new(caret_top.x, underline_y),
                                Pos2::new(caret_top.x + preedit_w, underline_y),
                            ],
                            Stroke::new(1.0, palette.result),
                        );
                    }
                }

                if let Some(outcome) = outcome {
                    match outcome.placement() {
                        ResultPlacement::Inline => {
                            if !eval_embedded
                                && !*result_embedded
                                && let Some(result_layout) = display_result_layout(
                                    outcome,
                                    result_matrix.as_ref(),
                                    None,
                                    &style,
                                    shaper,
                                )
                            {
                                let combined = layout_equals_result(result_layout, &style, shaper);
                                let origin = Point {
                                    x: content_origin.x + expr_width + RESULT_GAP,
                                    y: content_origin.y + expr_baseline - combined.baseline().0,
                                };
                                let ops = layout_to_draw_ops(&combined, origin);
                                paint_draw_ops(
                                    painter,
                                    canvas_min,
                                    &self.model.view,
                                    &ops,
                                    palette,
                                    DrawOpPaintStyle {
                                        override_color: if disabled {
                                            Some(palette.disabled_ink)
                                        } else {
                                            None
                                        },
                                        is_unit: &unit_pred,
                                        embedded_eval: None,
                                    },
                                );
                            }
                        }
                        ResultPlacement::Below => {
                            // Errors outline the region; the message strip is
                            // painted above all regions for the current one.
                        }
                    }
                }
            }
            RegionDisplayKind::RichText {
                document,
                outcomes,
                editing,
            } => {
                let page_origin = self.sheet.page_origin(region.page);
                let content_origin = Point {
                    x: page_origin.x + region.pos.x + REGION_PADDING,
                    y: page_origin.y + region.pos.y + REGION_PADDING,
                };
                let wrap_width = (region.bounds.width - 2.0 * REGION_PADDING).max(1.0);
                let active_editing = *editing && self.editor.active_region() == Some(region.id);
                let active_embedded_id = if active_editing {
                    self.editor
                        .active_rich_text_editor()
                        .and_then(|editor| editor.embedded_edit().map(|edit| edit.id))
                } else {
                    None
                };
                let layout = {
                    let active_embedded = if active_editing {
                        self.editor.active_rich_text_editor().and_then(|editor| {
                            editor.embedded_edit().map(|edit| (edit.id, &edit.editor))
                        })
                    } else {
                        None
                    };
                    layout_rich_region(
                        document,
                        outcomes,
                        wrap_width,
                        painter,
                        zoom,
                        active_embedded,
                    )
                };
                let selection = active_editing
                    .then(|| {
                        self.editor
                            .active_rich_text_editor()
                            .map(RichTextEditor::selection)
                    })
                    .flatten();
                if let Some(selection) = selection
                    && !selection.is_empty()
                {
                    for rect in layout.selection_rects(document, selection.start(), selection.end())
                    {
                        let screen = local_rect_to_screen(
                            &self.model.view,
                            rect,
                            content_origin,
                            canvas_min,
                        );
                        painter.rect_filled(screen, 0.0, palette.editor_selection);
                    }
                }
                let link_color = Color32::from_rgb(0x05, 0x63, 0xC1);
                let defined_names = self.defined_names_up_to(region.id);
                let unit_pred = |name: &str| is_unit_symbol_in_scope(name, &defined_names);
                for line in &layout.lines {
                    let baseline_screen = doc_point_to_screen(
                        &self.model.view,
                        Point {
                            x: content_origin.x,
                            y: content_origin.y + line.baseline,
                        },
                        canvas_min,
                    )
                    .y;
                    if let Some(marker) = &line.marker {
                        let x_screen = doc_point_to_screen(
                            &self.model.view,
                            Point {
                                x: content_origin.x + marker.x,
                                y: content_origin.y + line.baseline,
                            },
                            canvas_min,
                        )
                        .x;
                        paint_rich_text(
                            painter,
                            Pos2::new(x_screen, baseline_screen),
                            &marker.text,
                            (TEXT_FONT_SIZE * zoom).max(1.0),
                            &RunFont {
                                family: None,
                                size_pt: TEXT_FONT_SIZE,
                                bold: true,
                                italic: false,
                            },
                            palette.ink,
                        );
                    }
                    for segment in &line.segments {
                        match &segment.kind {
                            RichTextSegmentKind::Text {
                                text, style, url, ..
                            } => {
                                if text.is_empty() {
                                    continue;
                                }
                                let x_doc = content_origin.x + segment.x;
                                let baseline_doc = content_origin.y + segment.baseline;
                                let segment_screen = doc_point_to_screen(
                                    &self.model.view,
                                    Point {
                                        x: x_doc,
                                        y: baseline_doc,
                                    },
                                    canvas_min,
                                );
                                let x_screen = segment_screen.x;
                                let segment_baseline_screen = segment_screen.y;
                                let visual_width = segment.visual_width();
                                let size = (segment.font_size * zoom).max(1.0);
                                if let Some(highlight) =
                                    style.highlight.as_deref().and_then(color32_from_html)
                                    && highlight.a() > 0
                                {
                                    let rect = doc_rect_to_screen(
                                        &self.model.view,
                                        DocRect::new(
                                            x_doc,
                                            baseline_doc - segment.font_size * 0.95,
                                            visual_width,
                                            segment.font_size * 1.25,
                                        ),
                                        canvas_min,
                                    );
                                    painter.rect_filled(rect, 0.0, highlight);
                                }
                                let color = style
                                    .color
                                    .as_deref()
                                    .and_then(color32_from_html)
                                    .unwrap_or(if url.is_some() {
                                        link_color
                                    } else {
                                        palette.ink
                                    });
                                let font = RunFont {
                                    family: style.font_family.as_deref(),
                                    size_pt: segment.font_size,
                                    bold: style.bold,
                                    italic: style.italic,
                                };
                                for (chunk_dx, chunk) in segment.justified_chunks() {
                                    paint_rich_text(
                                        painter,
                                        Pos2::new(
                                            x_screen + chunk_dx * zoom,
                                            segment_baseline_screen,
                                        ),
                                        chunk,
                                        size,
                                        &font,
                                        color,
                                    );
                                }
                                let line_color = if url.is_some() && style.color.is_none() {
                                    link_color
                                } else {
                                    color
                                };
                                let width = (segment.font_size * 0.06 * zoom).max(1.0);
                                if style.underline || url.is_some() {
                                    let y =
                                        segment_baseline_screen + segment.font_size * 0.13 * zoom;
                                    painter.line_segment(
                                        [
                                            Pos2::new(x_screen, y),
                                            Pos2::new(x_screen + visual_width * zoom, y),
                                        ],
                                        Stroke::new(width, line_color),
                                    );
                                }
                                if style.strikethrough {
                                    let y =
                                        segment_baseline_screen - segment.font_size * 0.28 * zoom;
                                    painter.line_segment(
                                        [
                                            Pos2::new(x_screen, y),
                                            Pos2::new(x_screen + visual_width * zoom, y),
                                        ],
                                        Stroke::new(width, line_color),
                                    );
                                }
                            }
                            RichTextSegmentKind::EmbeddedMath {
                                inline: _,
                                id,
                                statement,
                                result_text,
                                metrics,
                                ..
                            } => {
                                let x_doc = content_origin.x + segment.x;
                                let baseline_doc = content_origin.y + segment.baseline;
                                let box_rect = DocRect::new(
                                    x_doc,
                                    baseline_doc - metrics.baseline,
                                    segment.width.max(1.0),
                                    metrics.height.max(1.0),
                                );
                                let box_screen =
                                    doc_rect_to_screen(&self.model.view, box_rect, canvas_min);
                                let is_active_embedded = active_embedded_id == Some(*id);
                                painter.rect_filled(
                                    box_screen,
                                    2.0,
                                    if is_active_embedded {
                                        palette.struct_selection_fill.gamma_multiply(0.45)
                                    } else {
                                        palette.struct_selection_fill.gamma_multiply(0.3)
                                    },
                                );
                                painter.rect_stroke(
                                    box_screen,
                                    2.0,
                                    Stroke::new(
                                        if is_active_embedded { 1.5 } else { 0.75 },
                                        if is_active_embedded {
                                            palette.active_math_border
                                        } else {
                                            palette.active_math_border.gamma_multiply(0.35)
                                        },
                                    ),
                                    StrokeKind::Inside,
                                );
                                let active_edit = if is_active_embedded {
                                    self.editor
                                        .active_rich_text_editor()
                                        .and_then(|editor| editor.embedded_edit())
                                } else {
                                    None
                                };
                                if let Some(edit) = active_edit {
                                    let style = LayoutStyle::new(TEXT_FONT_SIZE);
                                    let eval_text = embedded_eval_text_for_struct(
                                        &edit.editor,
                                        outcomes.get(id),
                                    );
                                    let (layout_box, slot_map) =
                                        edit.editor.to_layout_box_with_eval_and_units(
                                            &style,
                                            shaper,
                                            eval_text.as_deref(),
                                            Some(&unit_pred),
                                        );
                                    let math_origin = Point {
                                        x: x_doc + EMBEDDED_MATH_PAD_X,
                                        y: content_origin.y + segment.baseline - metrics.baseline
                                            + EMBEDDED_MATH_PAD_Y,
                                    };
                                    let selection_rect = if edit.select_all() {
                                        Some(
                                            slot_map
                                                .rect_for(&edit.editor.selected_path())
                                                .unwrap_or(DocRect::new(
                                                    0.0,
                                                    0.0,
                                                    layout_box.width().0.max(1.0),
                                                    layout_box.height().0.max(1.0),
                                                )),
                                        )
                                    } else if edit.editor.cursor().has_selection() {
                                        slot_map.rect_for(&edit.editor.selected_path())
                                    } else {
                                        None
                                    };
                                    if let Some(sel_rect) = selection_rect {
                                        let screen = local_rect_to_screen(
                                            &self.model.view,
                                            sel_rect,
                                            math_origin,
                                            canvas_min,
                                        );
                                        painter.rect_filled(
                                            screen,
                                            2.0,
                                            palette.struct_selection_fill,
                                        );
                                    }
                                    let result_color = match outcomes.get(id) {
                                        Some(Some(outcome)) if outcome.is_error() => palette.error,
                                        Some(Some(outcome)) if outcome.is_stale() => palette.stale,
                                        _ => palette.result,
                                    };
                                    let ops = layout_to_draw_ops(&layout_box, math_origin);
                                    paint_draw_ops(
                                        painter,
                                        canvas_min,
                                        &self.model.view,
                                        &ops,
                                        palette,
                                        DrawOpPaintStyle {
                                            override_color: None,
                                            is_unit: &unit_pred,
                                            embedded_eval: eval_text
                                                .as_deref()
                                                .map(|text| (text, result_color)),
                                        },
                                    );
                                    if let Some(caret) =
                                        edit.editor.caret_rect(&slot_map, shaper, 1.5)
                                    {
                                        let caret_top = doc_point_to_screen(
                                            &self.model.view,
                                            Point {
                                                x: math_origin.x + caret.x,
                                                y: math_origin.y + caret.y,
                                            },
                                            canvas_min,
                                        );
                                        let caret_bottom = doc_point_to_screen(
                                            &self.model.view,
                                            Point {
                                                x: math_origin.x + caret.x,
                                                y: math_origin.y + caret.bottom(),
                                            },
                                            canvas_min,
                                        );
                                        painter.line_segment(
                                            [caret_top, caret_bottom],
                                            Stroke::new((1.5 * zoom).max(1.0), palette.caret),
                                        );
                                    }
                                } else {
                                    let style = LayoutStyle::new(TEXT_FONT_SIZE);
                                    let layout_box = layout_statement_with_options(
                                        statement,
                                        &style,
                                        shaper,
                                        LayoutOptions::with_unit_predicate(&unit_pred),
                                    );
                                    let math_origin = Point {
                                        x: x_doc + EMBEDDED_MATH_PAD_X,
                                        y: content_origin.y + segment.baseline
                                            - layout_box.baseline().0,
                                    };
                                    let ops = layout_to_draw_ops(&layout_box, math_origin);
                                    paint_draw_ops(
                                        painter,
                                        canvas_min,
                                        &self.model.view,
                                        &ops,
                                        palette,
                                        DrawOpPaintStyle {
                                            override_color: None,
                                            is_unit: &unit_pred,
                                            embedded_eval: None,
                                        },
                                    );
                                    if let Some(result) = result_text {
                                        let result_x_doc = math_origin.x
                                            + layout_box.width().0.max(0.0)
                                            + EMBEDDED_MATH_RESULT_GAP;
                                        let result_color = match outcomes.get(id) {
                                            Some(Some(outcome)) if outcome.is_error() => {
                                                Some(palette.error)
                                            }
                                            Some(Some(outcome)) if outcome.is_stale() => {
                                                Some(palette.stale)
                                            }
                                            _ => None,
                                        };
                                        let combined = crate::formatting::embedded_result_layout(
                                            result, &style, shaper,
                                        );
                                        let result_origin = Point {
                                            x: result_x_doc,
                                            y: baseline_doc - combined.baseline().0,
                                        };
                                        paint_draw_ops(
                                            painter,
                                            canvas_min,
                                            &self.model.view,
                                            &layout_to_draw_ops(&combined, result_origin),
                                            palette,
                                            DrawOpPaintStyle {
                                                override_color: result_color,
                                                is_unit: &unit_pred,
                                                embedded_eval: None,
                                            },
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                if active_editing
                    && active_embedded_id.is_none()
                    && let Some(selection) = selection
                {
                    let caret = layout.caret_rect(document, selection.focus, TEXT_FONT_SIZE);
                    let caret_top = doc_point_to_screen(
                        &self.model.view,
                        Point {
                            x: content_origin.x + caret.x,
                            y: content_origin.y + caret.top,
                        },
                        canvas_min,
                    );
                    let caret_bottom = doc_point_to_screen(
                        &self.model.view,
                        Point {
                            x: content_origin.x + caret.x,
                            y: content_origin.y + caret.top + caret.height,
                        },
                        canvas_min,
                    );
                    painter.line_segment(
                        [caret_top, caret_bottom],
                        Stroke::new((1.5 * zoom).max(1.0), palette.caret),
                    );
                    let preedit = self.editor.ime_preedit();
                    if !preedit.is_empty() {
                        painter.text(
                            caret_top,
                            egui::Align2::LEFT_TOP,
                            preedit,
                            FontId::new(
                                (TEXT_FONT_SIZE * zoom).max(1.0),
                                rich_text_font_family(None, false, false),
                            ),
                            palette.result,
                        );
                    }
                }
            }
            RegionDisplayKind::Text { text, editing } => {
                let page_origin = self.sheet.page_origin(region.page);
                let content_origin = Point {
                    x: page_origin.x + region.pos.x + REGION_PADDING,
                    y: page_origin.y + region.pos.y + REGION_PADDING,
                };
                let wrap_width = (region.bounds.width - 2.0 * REGION_PADDING).max(1.0);
                let geometry = TextGeometry::new_with_measurer(
                    text,
                    wrap_width,
                    TEXT_FONT_SIZE,
                    TEXT_LINE_HEIGHT,
                    shaper,
                );
                let active_editing = *editing && self.editor.active_region() == Some(region.id);
                let selection = active_editing
                    .then(|| self.editor.active_selection())
                    .flatten();
                if let Some(selection) = selection {
                    for rect in geometry.selection_rects(text, &selection.byte_range()) {
                        let screen = local_rect_to_screen(
                            &self.model.view,
                            rect,
                            content_origin,
                            canvas_min,
                        );
                        painter.rect_filled(screen, 0.0, palette.editor_selection);
                    }
                }
                let size = (TEXT_FONT_SIZE * zoom).max(1.0);
                // Same face as rich text regions and the PDF export.
                let font = FontId::new(size, rich_text_font_family(None, false, false));
                for (index, line) in geometry.lines.iter().enumerate() {
                    if line.start >= line.end || line.end > text.len() {
                        continue;
                    }
                    let line_doc = Point {
                        x: content_origin.x,
                        y: content_origin.y + geometry.line_top(index),
                    };
                    let line_screen = doc_point_to_screen(&self.model.view, line_doc, canvas_min);
                    let text_color = if disabled {
                        palette.disabled_ink
                    } else {
                        palette.ink
                    };
                    let job = LayoutJob::simple_singleline(
                        text[line.start..line.end].to_string(),
                        font.clone(),
                        text_color,
                    );
                    let galley = painter.layout_job(job);
                    painter.galley(line_screen, galley, text_color);
                }
                if active_editing && let Some(selection) = selection {
                    let caret = geometry.caret_rect(text, selection.focus);
                    let caret_top = doc_point_to_screen(
                        &self.model.view,
                        Point {
                            x: content_origin.x + caret.x,
                            y: content_origin.y + caret.y,
                        },
                        canvas_min,
                    );
                    let caret_bottom = doc_point_to_screen(
                        &self.model.view,
                        Point {
                            x: content_origin.x + caret.x,
                            y: content_origin.y + caret.y + caret.height,
                        },
                        canvas_min,
                    );
                    painter.line_segment(
                        [caret_top, caret_bottom],
                        Stroke::new((1.5 * zoom).max(1.0), palette.caret),
                    );
                    let preedit = self.editor.ime_preedit();
                    if !preedit.is_empty() {
                        let preedit_pos = doc_point_to_screen(
                            &self.model.view,
                            Point {
                                x: content_origin.x + caret.x,
                                y: content_origin.y + caret.y,
                            },
                            canvas_min,
                        );
                        painter.text(
                            preedit_pos,
                            egui::Align2::LEFT_TOP,
                            preedit,
                            font.clone(),
                            palette.result,
                        );
                        let underline = egui::Rect::from_min_size(
                            preedit_pos,
                            Vec2::new(
                                shaper.measure_width(preedit, TEXT_FONT_SIZE) * zoom,
                                size * 1.2,
                            ),
                        );
                        painter.line_segment(
                            [underline.left_bottom(), underline.right_bottom()],
                            Stroke::new(1.0, palette.result),
                        );
                    }
                }
            }
            RegionDisplayKind::Plot { plot, render } => {
                let page_origin = self.sheet.page_origin(region.page);
                let content_origin = Point {
                    x: page_origin.x + region.pos.x + REGION_PADDING,
                    y: page_origin.y + region.pos.y + REGION_PADDING,
                };
                paint_plot_scene(
                    painter,
                    canvas_min,
                    &self.model.view,
                    render,
                    content_origin,
                );
                // The current region already shows its message on the strip
                // beneath it.
                let is_current =
                    self.editor.active_region().or(self.model.selected_region) == Some(region.id);
                if let Some(error) = render.error.as_ref().filter(|_| !is_current) {
                    let area = render.scene.plot_area;
                    let error_doc = Point {
                        x: content_origin.x + area.x as f32 + 8.0,
                        y: content_origin.y + area.y as f32 + 15.0,
                    };
                    let error_screen = doc_point_to_screen(&self.model.view, error_doc, canvas_min);
                    let font_size = (9.5 * zoom).max(1.0);
                    let mut job = LayoutJob::simple(
                        format!("Plot error: {error}"),
                        FontId::proportional(font_size),
                        palette.error,
                        ((area.width as f32).max(40.0) * zoom - 16.0).max(20.0),
                    );
                    job.wrap.max_rows = 3;
                    let galley = painter.layout_job(job);
                    painter.galley(error_screen, galley, palette.error);
                }
                if plot.show_axis_expressions {
                    let active_edit = self
                        .plot_field_edit
                        .as_ref()
                        .filter(|edit| edit.region_id == region.id);
                    for field in &render.fields {
                        let is_active = active_edit.is_some_and(|edit| edit.field == field.id);
                        if !plot_ui::field_is_visible(field, selected) && !is_active {
                            continue;
                        }
                        let field_doc = DocRect::new(
                            content_origin.x + field.rect.x,
                            content_origin.y + field.rect.y,
                            field.rect.width,
                            field.rect.height,
                        );
                        let field_screen =
                            doc_rect_to_screen(&self.model.view, field_doc, canvas_min);
                        if !field_screen.intersects(painter.clip_rect()) {
                            continue;
                        }
                        if is_active {
                            painter.rect_filled(field_screen, 2.0, palette.accent_fill);
                            painter.rect_stroke(
                                field_screen,
                                2.0,
                                Stroke::new(1.5, palette.selection_border),
                                StrokeKind::Inside,
                            );
                        } else if selected {
                            painter.rect_filled(
                                field_screen,
                                2.0,
                                palette.page.gamma_multiply(0.94),
                            );
                            painter.rect_stroke(
                                field_screen,
                                2.0,
                                Stroke::new(1.0, palette.region_border),
                                StrokeKind::Inside,
                            );
                        }
                        let editing_this = if is_active { active_edit } else { None };
                        let raw_value =
                            editing_this.map_or(field.value.as_str(), |edit| edit.buffer.text());
                        let is_placeholder = raw_value.is_empty();
                        let display = if is_placeholder {
                            field.placeholder.as_str()
                        } else {
                            raw_value
                        };
                        let text_color = if is_placeholder {
                            if is_active || selected {
                                palette.ink.gamma_multiply(0.58)
                            } else {
                                palette.ink.gamma_multiply(0.48)
                            }
                        } else {
                            palette.ink
                        };
                        let field_font_pt = (field.rect.height * 0.72).clamp(6.0, 9.5);
                        let field_top_left_doc = Point {
                            x: content_origin.x + field.rect.x,
                            y: content_origin.y + field.rect.y,
                        };
                        let mut text_offset_doc = 5.0_f32;
                        if let Some(color) = field.swatch {
                            let swatch_x0 = field_screen.min.x + 4.0 * zoom;
                            let swatch_x1 = swatch_x0 + 8.0 * zoom;
                            let swatch_y = field_screen.center().y;
                            painter.line_segment(
                                [
                                    Pos2::new(swatch_x0, swatch_y),
                                    Pos2::new(swatch_x1, swatch_y),
                                ],
                                Stroke::new((1.8 * zoom).max(1.4), plot_color32(color)),
                            );
                            text_offset_doc += 13.0;
                        }
                        let text_offset_screen = text_offset_doc * zoom;
                        let mut drew_typeset = false;
                        if editing_this.is_none() && !is_placeholder {
                            drew_typeset = paint_plot_field_typeset(
                                painter,
                                canvas_min,
                                &self.model.view,
                                palette,
                                shaper,
                                field_screen.shrink(0.5),
                                field_top_left_doc,
                                (field.rect.width, field.rect.height),
                                text_offset_doc,
                                display,
                                field_font_pt,
                                text_color,
                            );
                        }
                        if !drew_typeset {
                            let full_text = format!("{}{}", field.prefix, display);
                            let job = LayoutJob::simple_singleline(
                                full_text,
                                FontId::proportional((field_font_pt * zoom).max(1.0)),
                                text_color,
                            );
                            let galley = painter.layout_job(job);
                            let text_x = field_screen.min.x + text_offset_screen;
                            let text_y = field_screen.center().y - galley.size().y * 0.5;
                            let clip_painter = painter.with_clip_rect(field_screen.shrink(1.0));
                            clip_painter.galley(Pos2::new(text_x, text_y), galley, text_color);
                        }
                        if let Some(edit) = editing_this {
                            let caret_byte = edit.buffer.caret().min(raw_value.len());
                            let before = format!("{}{}", field.prefix, &raw_value[..caret_byte]);
                            let caret_dx = shaper.measure_width(&before, field_font_pt) * zoom;
                            let caret_x = (field_screen.min.x + text_offset_screen + caret_dx)
                                .min(field_screen.max.x - 2.0);
                            painter.line_segment(
                                [
                                    Pos2::new(caret_x, field_screen.min.y + 2.0),
                                    Pos2::new(caret_x, field_screen.max.y - 2.0),
                                ],
                                Stroke::new((1.5 * zoom).max(1.0), palette.caret),
                            );
                        }
                    }
                }
                if let Some(hover) = hover {
                    let area_doc = DocRect::new(
                        content_origin.x + render.scene.plot_area.x as f32,
                        content_origin.y + render.scene.plot_area.y as f32,
                        render.scene.plot_area.width as f32,
                        render.scene.plot_area.height as f32,
                    );
                    let area_screen = doc_rect_to_screen(&self.model.view, area_doc, canvas_min);
                    let pointer_doc = Point {
                        x: content_origin.x + hover.content_point.x,
                        y: content_origin.y + hover.content_point.y,
                    };
                    let pointer_screen =
                        doc_point_to_screen(&self.model.view, pointer_doc, canvas_min);
                    if area_screen.contains(pointer_screen) {
                        let crosshair_color = palette.selection_border.gamma_multiply(0.78);
                        let crosshair_stroke = Stroke::new(1.0, crosshair_color);
                        painter.line_segment(
                            [
                                Pos2::new(pointer_screen.x, area_screen.min.y),
                                Pos2::new(pointer_screen.x, area_screen.max.y),
                            ],
                            crosshair_stroke,
                        );
                        painter.line_segment(
                            [
                                Pos2::new(area_screen.min.x, pointer_screen.y),
                                Pos2::new(area_screen.max.x, pointer_screen.y),
                            ],
                            crosshair_stroke,
                        );
                        painter.circle_filled(
                            pointer_screen,
                            (3.0 * zoom).max(2.0),
                            palette.selection_border,
                        );
                        let font_size = (9.5 * zoom).max(1.0);
                        let job = LayoutJob::simple_singleline(
                            hover.readout.clone(),
                            FontId::proportional(font_size),
                            palette.ink,
                        );
                        let galley = painter.layout_job(job);
                        let pad = 4.0;
                        let readout_rect = egui::Rect::from_min_size(
                            Pos2::new(area_screen.min.x + 4.0, area_screen.min.y + 4.0),
                            Vec2::new(galley.size().x + 2.0 * pad, galley.size().y + 2.0 * pad),
                        );
                        painter.rect_filled(readout_rect, 2.0, palette.page.gamma_multiply(0.94));
                        painter.rect_stroke(
                            readout_rect,
                            2.0,
                            Stroke::new(1.0, palette.region_border),
                            StrokeKind::Inside,
                        );
                        painter.galley(
                            Pos2::new(readout_rect.min.x + pad, readout_rect.min.y + pad),
                            galley,
                            palette.ink,
                        );
                    }
                }
            }
        }
    }
}

impl eframe::App for MathcrabApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

/// Status-bar banner: the Dismiss button is laid out first on the right so it
/// is always on screen; the message wraps (and is elided after
/// [`STATUS_BANNER_MAX_ROWS`]) in the remaining width. Returns `true` when
/// Dismiss was clicked.
fn status_banner(
    ui: &mut egui::Ui,
    message: &str,
    color: Color32,
    live: egui::accesskit::Live,
    description: &'static str,
    dismiss_hint: &'static str,
) -> bool {
    // A new message can change the banner's wrapped height, but the bottom
    // panel only adopts its content height on the next pass. Re-run this
    // frame once so the first displayed frame is laid out at the final size
    // (otherwise the banner can overflow the window until the next input).
    let message_hash = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        message.hash(&mut hasher);
        hasher.finish()
    };
    let last_hash_id = status_banner_hash_id();
    let changed = ui.ctx().data_mut(|data| {
        let changed = data.get_temp::<u64>(last_hash_id) != Some(message_hash);
        data.insert_temp(last_hash_id, message_hash);
        changed
    });
    if changed {
        ui.ctx().request_discard("status banner message changed");
    }
    let (_, dismissed) = egui::Sides::new().shrink_left().wrap().show(
        ui,
        |ui| {
            let mut job = LayoutJob::single_section(
                message.to_owned(),
                TextFormat::simple(egui::TextStyle::Body.resolve(ui.style()), color),
            );
            job.wrap.max_rows = STATUS_BANNER_MAX_ROWS;
            job.wrap.overflow_character = Some('…');
            let response = ui.add(egui::Label::new(job));
            ui.ctx().accesskit_node_builder(response.id, |node| {
                node.set_live(live);
                node.set_description(description);
            });
            response.on_hover_text(message);
        },
        |ui| ui.button("Dismiss").on_hover_text(dismiss_hint).clicked(),
    );
    dismissed
}

/// Temp-memory key holding the hash of the banner message shown last frame.
fn status_banner_hash_id() -> egui::Id {
    egui::Id::unique("mathcrab-status-banner-message")
}

fn region_error_message(region: &RegionDisplay) -> Option<String> {
    match &region.kind {
        RegionDisplayKind::Math {
            outcome,
            parse_error,
            ..
        } => {
            let mut parts = Vec::new();
            if let Some(diagnostic) = parse_error {
                parts.push(diagnostic.to_string());
            }
            if let Some(outcome) = outcome
                && (outcome.is_error() || outcome.stale_was_error())
            {
                let text = outcome.sheet_text();
                if !parts.iter().any(|part| part == &text) {
                    parts.push(text);
                }
            }
            if parts.is_empty() {
                None
            } else {
                Some(parts.join("\n"))
            }
        }
        RegionDisplayKind::Plot { render, .. } => render.error.clone(),
        RegionDisplayKind::RichText { outcomes, .. } => {
            let errors: Vec<String> = outcomes
                .values()
                .filter_map(|outcome| {
                    outcome
                        .as_ref()
                        .filter(|outcome| outcome.is_error() || outcome.stale_was_error())
                        .map(|outcome| outcome.sheet_text())
                })
                .collect();
            if errors.is_empty() {
                None
            } else {
                Some(errors.join("\n"))
            }
        }
        RegionDisplayKind::Text { .. } => None,
    }
}

fn region_accessibility_description(
    region: &RegionDisplay,
    selected: bool,
    editing: bool,
) -> String {
    let kind = match &region.kind {
        RegionDisplayKind::Math { .. } => "Math region",
        RegionDisplayKind::Text { .. } | RegionDisplayKind::RichText { .. } => "Text region",
        RegionDisplayKind::Plot { plot, .. } => match plot.plot.kind {
            PlotKind::Xy => "XY plot region",
            PlotKind::Polar => "Polar plot region",
            PlotKind::Contour => "Contour plot region",
            PlotKind::Plot3D => "3D plot region",
        },
    };
    let state = if editing {
        "editing"
    } else if selected {
        "selected"
    } else {
        "not selected"
    };
    let instructions = if editing {
        "Type to edit; Esc leaves edit mode."
    } else {
        "Enter edits; F2 opens All Functions; arrows move; Shift+arrows resize; Ctrl+A selects all; Ctrl+C/X/V copy, cut or paste regions; Delete removes."
    };
    format!(
        "{kind} {} on page {}. {state}. {instructions}",
        region.id,
        region.page + 1
    )
}

fn collect_nested_region_ids(kind: &RegionKind, out: &mut Vec<u64>) {
    match kind {
        RegionKind::RichText(document) => {
            for paragraph in &document.paragraphs {
                for inline in &paragraph.inlines {
                    if let InlineNode::EmbeddedMath { id, .. } = inline {
                        out.push(*id);
                    }
                }
            }
        }
        RegionKind::Area(area) => {
            for child in &area.children {
                out.push(child.id);
                collect_nested_region_ids(&child.kind, out);
            }
        }
        RegionKind::SolveBlock(block) => {
            for child in &block.children {
                out.push(child.region.id);
                collect_nested_region_ids(&child.region.kind, out);
            }
        }
        _ => {}
    }
}

fn reassign_nested_region_ids(
    kind: &mut RegionKind,
    worksheet: &mut mathcrab_document::Worksheet,
    old_to_new: &mut BTreeMap<u64, u64>,
) -> Option<()> {
    match kind {
        RegionKind::RichText(document) => {
            for paragraph in &mut document.paragraphs {
                for inline in &mut paragraph.inlines {
                    if let InlineNode::EmbeddedMath { id, .. } = inline {
                        let old = *id;
                        let new = worksheet.allocate_region_id()?;
                        *id = new;
                        old_to_new.insert(old, new);
                    }
                }
            }
        }
        RegionKind::Area(area) => {
            for child in &mut area.children {
                let old = child.id;
                let new = worksheet.allocate_region_id()?;
                child.id = new;
                old_to_new.insert(old, new);
                reassign_nested_region_ids(&mut child.kind, worksheet, old_to_new)?;
            }
        }
        RegionKind::SolveBlock(block) => {
            for child in &mut block.children {
                let old = child.region.id;
                let new = worksheet.allocate_region_id()?;
                child.region.id = new;
                old_to_new.insert(old, new);
                reassign_nested_region_ids(&mut child.region.kind, worksheet, old_to_new)?;
            }
        }
        _ => {}
    }
    Some(())
}

fn insert_clipped_region(
    worksheet: &mut mathcrab_document::Worksheet,
    item: &ClippedRegion,
    page: usize,
    pos: mathcrab_document::Position,
) -> Option<u64> {
    let mut kind = item.region.kind.clone();
    let mut old_to_new = BTreeMap::new();
    reassign_nested_region_ids(&mut kind, worksheet, &mut old_to_new)?;
    let new_id = worksheet.add(pos, kind);
    if let Some(region) = worksheet.region_mut(new_id) {
        region.disable_calc = item.region.disable_calc;
        region.show_border = item.region.show_border;
        region.optimize = item.region.optimize;
        region.display_unit = item.region.display_unit.clone();
        region.result_format = item.region.result_format.clone();
    }
    if let Some(size) = item.size {
        worksheet.set_region_size(new_id, Some(size));
    }
    if page > 0 {
        worksheet.set_region_page(new_id, page);
    }
    for (old, new) in &old_to_new {
        if let Some(Some(size)) = item.nested_sizes.get(old) {
            worksheet.set_region_size(*new, Some(*size));
        }
        if page > 0 {
            worksheet.set_region_page(*new, page);
        }
    }
    Some(new_id)
}

fn clipboard_region_summary(kind: &RegionKind) -> String {
    match kind {
        RegionKind::Math(statement) => linear_source_for_statement(statement),
        RegionKind::Text(text) => text.clone(),
        RegionKind::RichText(document) => document.plain_text(),
        RegionKind::Plot(plot) => format!("[{:?} plot]", plot.plot.kind),
        RegionKind::Area(area) => format!("[Area with {} region(s)]", area.children.len()),
        RegionKind::SolveBlock(block) => {
            format!(
                "[Solve Block with {} child region(s)]",
                block.children.len()
            )
        }
        RegionKind::Table(_) => "[Input Table]".to_string(),
        RegionKind::Image(_) => "[Image]".to_string(),
        RegionKind::PageBreak => "[Page Break]".to_string(),
        RegionKind::Include(include) => format!("[Include {}]", include.path),
        RegionKind::Control(control) => format!("[Control {}]", control.label),
    }
}

/// Fixed height of the Ribbon body strip shared by all nine tabs.
const RIBBON_BODY_HEIGHT: f32 = 68.0;
/// Minimum height of one row inside a grouped Ribbon section.
const RIBBON_ROW_HEIGHT: f32 = 22.0;

/// Render the Ribbon body in a clipped, fixed-height strip so switching tabs
/// never changes the toolbar height or moves the worksheet page.
fn ribbon_body<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let width = ui.available_width();
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(width, RIBBON_BODY_HEIGHT), egui::Sense::hover());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(0.0, 1.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing = Vec2::new(1.0, 1.0);
    child.spacing_mut().button_padding = Vec2::new(2.0, 1.0);
    // Compact Prime-style ribbon typography so all nine tabs fit 1280px.
    let mut style: egui::Style = (**child.style()).clone();
    for text_style in [egui::TextStyle::Button, egui::TextStyle::Body] {
        if let Some(font_id) = style.text_styles.get_mut(&text_style) {
            font_id.size = 10.0;
        }
    }
    child.set_style(style);
    add(&mut child)
}

/// Lay out one consistent compact row inside a Ribbon group.
fn ribbon_row<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.set_min_height(RIBBON_ROW_HEIGHT);
        ui.spacing_mut().item_spacing.x = 2.0;
        add(ui)
    })
    .inner
}

/// Render one grouped Ribbon section with a vertical divider and footer label.
fn ribbon_group<R>(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let result = ui
        .vertical(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(3.0, 1.0);
            let inner = add(ui);
            ui.label(
                egui::RichText::new(label)
                    .size(9.0)
                    .color(ui.visuals().weak_text_color()),
            );
            inner
        })
        .inner;
    ui.separator();
    result
}

/// Searchable list of the fonts installed on this machine. Returns the family
/// the user picked.
fn font_family_picker(ui: &mut egui::Ui, current: Option<&str>) -> Option<String> {
    const LIST_HEIGHT: f32 = 320.0;
    let current = current.unwrap_or(DEFAULT_TEXT_FAMILY);
    let query_id = ui.scope_id().with("text_font_query");
    let mut picked = None;
    let combo = egui::ComboBox::new("text_font_family", "Font")
        .selected_text(current)
        .width(116.0)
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
    if combo.inner.is_none() {
        ui.data_mut(|data| data.remove::<String>(query_id));
    }
    picked
}

/// Render the two-row `Text Formatting` Ribbon tab so every Font, Paragraph,
/// Styles, Link, Embedded Math and Find/Replace control stays visible at the
/// application's default window width.
fn show_text_formatting_ribbon(
    ui: &mut egui::Ui,
    current_text_format: Option<&CurrentTextFormat>,
    text_actions: &mut Vec<TextFormatAction>,
    ribbon_actions: &mut Vec<RibbonAction>,
    open_hyperlink: &mut bool,
    insert_inline_math: &mut bool,
) {
    let fmt = current_text_format;
    let enabled = fmt.is_some();
    ribbon_group(ui, "Font & Style", |ui| {
        ribbon_row(ui, |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                let style_name = fmt.map_or(NamedTextStyle::Normal, |f| f.style_name);
                let style_label = match style_name {
                    NamedTextStyle::Normal => "Normal",
                    NamedTextStyle::Title => "Title",
                    NamedTextStyle::Heading1 => "Heading 1",
                    NamedTextStyle::Heading2 => "Heading 2",
                    NamedTextStyle::Heading3 => "Heading 3",
                };
                ui.menu_button(format!("Styles: {style_label}"), |ui| {
                    for (style, label) in [
                        (NamedTextStyle::Normal, "Normal"),
                        (NamedTextStyle::Title, "Title"),
                        (NamedTextStyle::Heading1, "Heading 1"),
                        (NamedTextStyle::Heading2, "Heading 2"),
                        (NamedTextStyle::Heading3, "Heading 3"),
                    ] {
                        if ui.button(label).clicked() {
                            text_actions.push(TextFormatAction::SetNamedStyle(style));
                            ui.close();
                        }
                    }
                })
                .response
                .on_hover_text("Paragraph text style preset");
                if ui
                    .button("Clear Formatting")
                    .on_hover_text("Clear character and paragraph formatting")
                    .clicked()
                {
                    text_actions.push(TextFormatAction::ClearFormatting);
                }
                if let Some(family) =
                    font_family_picker(ui, fmt.and_then(|f| f.font_family.as_deref()))
                {
                    text_actions.push(TextFormatAction::SetFontFamily(Some(family)));
                }
                let size = fmt
                    .and_then(|f| f.font_size)
                    .unwrap_or(DEFAULT_RICH_TEXT_FONT_SIZE);
                egui::ComboBox::new("text_font_size", "Size")
                    .selected_text(format!("{size:.0} pt"))
                    .width(62.0)
                    .show_ui(ui, |ui| {
                        for &candidate in TEXT_FONT_SIZES {
                            if ui
                                .selectable_label(
                                    (size - candidate).abs() < 0.01,
                                    format!("{candidate:.0} pt"),
                                )
                                .clicked()
                            {
                                text_actions.push(TextFormatAction::SetFontSize(Some(candidate)));
                            }
                        }
                    });
            });
        });
        ribbon_row(ui, |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                if ui
                    .selectable_label(fmt.is_some_and(|f| f.bold), "B")
                    .on_hover_text("Bold (Ctrl+B)")
                    .clicked()
                {
                    text_actions.push(TextFormatAction::ToggleBold);
                }
                if ui
                    .selectable_label(fmt.is_some_and(|f| f.italic), "I")
                    .on_hover_text("Italic (Ctrl+I)")
                    .clicked()
                {
                    text_actions.push(TextFormatAction::ToggleItalic);
                }
                if ui
                    .selectable_label(fmt.is_some_and(|f| f.underline), "U")
                    .on_hover_text("Underline (Ctrl+U)")
                    .clicked()
                {
                    text_actions.push(TextFormatAction::ToggleUnderline);
                }
                if ui
                    .selectable_label(fmt.is_some_and(|f| f.strikethrough), "S")
                    .on_hover_text("Strikethrough")
                    .clicked()
                {
                    text_actions.push(TextFormatAction::ToggleStrikethrough);
                }
                if ui
                    .selectable_label(fmt.is_some_and(|f| f.script == TextScript::Subscript), "x₂")
                    .on_hover_text("Subscript")
                    .clicked()
                {
                    text_actions.push(TextFormatAction::ToggleSubscript);
                }
                if ui
                    .selectable_label(
                        fmt.is_some_and(|f| f.script == TextScript::Superscript),
                        "x²",
                    )
                    .on_hover_text("Superscript")
                    .clicked()
                {
                    text_actions.push(TextFormatAction::ToggleSuperscript);
                }
                ui.menu_button("A Color", |ui| {
                    ui.set_min_width(172.0);
                    ui.label(egui::RichText::new("Font Color").strong());
                    if let Some(choice) = color_swatch_picker(
                        ui,
                        "text_color_grid",
                        TEXT_COLOR_PALETTE,
                        "Automatic",
                        fmt.and_then(|f| f.color.as_deref()),
                        "Automatic",
                        "Automatic (default text color)",
                    ) {
                        text_actions.push(TextFormatAction::SetColor(choice));
                        ui.close();
                    }
                })
                .response
                .on_hover_text("Font color");
                ui.menu_button("Highlight", |ui| {
                    ui.set_min_width(172.0);
                    ui.label(egui::RichText::new("Highlight Color").strong());
                    if let Some(choice) = color_swatch_picker(
                        ui,
                        "text_highlight_grid",
                        TEXT_HIGHLIGHT_PALETTE,
                        "No Highlight",
                        fmt.and_then(|f| f.highlight.as_deref()),
                        "No Highlight",
                        "Remove text highlight",
                    ) {
                        text_actions.push(TextFormatAction::SetHighlight(choice));
                        ui.close();
                    }
                })
                .response
                .on_hover_text("Text highlight color");
            });
        });
    });
    ribbon_group(ui, "Paragraph & Insert", |ui| {
        ribbon_row(ui, |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                let alignment = fmt.map_or(TextAlignment::Left, |f| f.alignment);
                for (value, label, hint) in [
                    (TextAlignment::Left, "Left", "Align left"),
                    (TextAlignment::Center, "Center", "Center"),
                    (TextAlignment::Right, "Right", "Align right"),
                    (TextAlignment::Justify, "Justify", "Justify"),
                ] {
                    if ui
                        .selectable_label(alignment == value, label)
                        .on_hover_text(hint)
                        .clicked()
                    {
                        text_actions.push(TextFormatAction::SetAlignment(value));
                    }
                }
                if ui
                    .selectable_label(
                        fmt.is_some_and(|f| f.list_kind == ListKind::Bullet),
                        "• List",
                    )
                    .on_hover_text("Toggle bulleted list")
                    .clicked()
                {
                    text_actions.push(TextFormatAction::ToggleList(ListKind::Bullet));
                }
                if ui
                    .selectable_label(
                        fmt.is_some_and(|f| f.list_kind == ListKind::Numbered),
                        "1. List",
                    )
                    .on_hover_text("Toggle numbered list")
                    .clicked()
                {
                    text_actions.push(TextFormatAction::ToggleList(ListKind::Numbered));
                }
                if ui
                    .button("Indent +")
                    .on_hover_text("Increase indentation")
                    .clicked()
                {
                    text_actions.push(TextFormatAction::IncreaseIndent);
                }
                if ui
                    .button("Indent −")
                    .on_hover_text("Decrease indentation")
                    .clicked()
                {
                    text_actions.push(TextFormatAction::DecreaseIndent);
                }
            });
        });
        ribbon_row(ui, |ui| {
            if ui
                .button("Link…")
                .on_hover_text("Insert or edit a hyperlink (Ctrl+K)")
                .clicked()
            {
                *open_hyperlink = true;
            }
            if ui
                .button("Embedded Math")
                .on_hover_text("Insert live inline embedded math (Ctrl+Shift+M)")
                .clicked()
            {
                *insert_inline_math = true;
            }
            if ui
                .button("Find…")
                .on_hover_text("Find text or math (Ctrl+F)")
                .clicked()
            {
                ribbon_actions.push(RibbonAction::OpenFind);
            }
            if ui
                .button("Replace…")
                .on_hover_text("Find and replace (Ctrl+H)")
                .clicked()
            {
                ribbon_actions.push(RibbonAction::OpenReplace);
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_header_footer_items(
    painter: &egui::Painter,
    view: &ViewState,
    canvas_min: Pos2,
    band: &DocRect,
    items: &[ResolvedHeaderFooterItem],
    header: bool,
    padding_left: f32,
    shaper: &EguiShaper<'_>,
    palette: Palette,
) {
    if items.is_empty() {
        return;
    }
    let zoom = view.zoom();
    let origin = page_presentation::header_footer_text_origin(band, header, padding_left);
    let font_size = HEADER_FOOTER_FONT_SIZE_PT;
    let font = FontId::new(
        (font_size * zoom).max(1.0),
        rich_text_font_family(None, false, false),
    );
    let mut cursor_x = origin.x;
    for item in items {
        match item {
            ResolvedHeaderFooterItem::Text(text)
            | ResolvedHeaderFooterItem::Field { value: text, .. }
            | ResolvedHeaderFooterItem::Math { source: text, .. } => {
                let pos = doc_point_to_screen(
                    view,
                    Point {
                        x: cursor_x,
                        y: origin.y,
                    },
                    canvas_min,
                );
                painter.text(pos, egui::Align2::LEFT_TOP, text, font.clone(), palette.ink);
                cursor_x += shaper.measure_width(text, font_size);
            }
            ResolvedHeaderFooterItem::Image(_) => {
                let rect = DocRect::new(cursor_x, origin.y, 24.0, font_size);
                let screen = doc_rect_to_screen(view, rect, canvas_min);
                painter.rect_stroke(
                    screen,
                    1.0,
                    Stroke::new(0.8, palette.page_border),
                    StrokeKind::Inside,
                );
                cursor_x += 28.0;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_document_region(
    painter: &egui::Painter,
    region: &DocumentRegionDisplay,
    doc_rect: DocRect,
    canvas_min: Pos2,
    view: &ViewState,
    palette: Palette,
    image_textures: &HashMap<u64, egui::TextureHandle>,
    disabled: bool,
    layout: &crate::document_regions::DocumentLayout,
    insertion_band: Option<mathcrab_document::SolveBlockRole>,
) {
    let screen = doc_rect_to_screen(view, doc_rect, canvas_min);
    let zoom = view.zoom();
    let ink = if disabled {
        palette.disabled_ink
    } else {
        palette.ink
    };
    match &region.kind {
        DocumentRegionKind::Area {
            collapsed,
            show_border,
            locked,
            child_count,
            has_errors,
            ..
        } => {
            let header_height = (AREA_HEADER_HEIGHT_PT * zoom).min(screen.height());
            let header_rect =
                egui::Rect::from_min_size(screen.min, Vec2::new(screen.width(), header_height));
            painter.rect_filled(header_rect, 2.0, palette.area_band);
            if *show_border {
                painter.rect_stroke(
                    screen,
                    2.0,
                    Stroke::new(1.0, palette.area_border),
                    StrokeKind::Inside,
                );
            }
            let toggle_size = (12.0 * zoom).max(8.0);
            let toggle = egui::Rect::from_min_size(
                Pos2::new(
                    screen.min.x + 4.0 * zoom,
                    screen.min.y + (header_height - toggle_size) * 0.5,
                ),
                Vec2::splat(toggle_size),
            );
            painter.rect_filled(toggle, 1.0, palette.page);
            painter.rect_stroke(
                toggle,
                1.0,
                Stroke::new(1.0, palette.area_border),
                StrokeKind::Inside,
            );
            let cy = toggle.center().y;
            painter.line_segment(
                [
                    Pos2::new(toggle.min.x + toggle_size * 0.22, cy),
                    Pos2::new(toggle.max.x - toggle_size * 0.22, cy),
                ],
                Stroke::new(1.3, palette.area_border),
            );
            if *collapsed {
                let cx = toggle.center().x;
                painter.line_segment(
                    [
                        Pos2::new(cx, toggle.min.y + toggle_size * 0.22),
                        Pos2::new(cx, toggle.max.y - toggle_size * 0.22),
                    ],
                    Stroke::new(1.3, palette.area_border),
                );
            }
            let mut title = format!(
                "Area — {} region(s){}{}",
                child_count,
                if *collapsed { " (collapsed)" } else { "" },
                if *locked { " (Locked)" } else { "" }
            );
            if *has_errors {
                title.push_str(" (!)");
            }
            painter.text(
                Pos2::new(
                    toggle.max.x + 6.0 * zoom,
                    screen.min.y + header_height * 0.5,
                ),
                egui::Align2::LEFT_CENTER,
                title,
                FontId::proportional((9.0 * zoom).max(7.0)),
                palette.area_border,
            );
        }
        DocumentRegionKind::Image { .. } => {
            if let Some(texture) = image_textures.get(&region.id) {
                painter.image(
                    texture.id(),
                    screen,
                    egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    if disabled {
                        Color32::from_white_alpha(120)
                    } else {
                        Color32::WHITE
                    },
                );
            } else {
                painter.rect_filled(screen, 2.0, palette.area_band);
                painter.rect_stroke(
                    screen,
                    2.0,
                    Stroke::new(1.0, palette.area_border),
                    StrokeKind::Inside,
                );
                painter.text(
                    screen.center(),
                    egui::Align2::CENTER_CENTER,
                    "Image unavailable",
                    FontId::proportional((9.0 * zoom).max(7.0)),
                    palette.disabled_ink,
                );
            }
            painter.rect_stroke(
                screen,
                2.0,
                Stroke::new(0.8, palette.table_grid),
                StrokeKind::Inside,
            );
        }
        DocumentRegionKind::Table { table } => {
            let columns = table.columns.len().max(1);
            let total_rows = 2 + table.rows.len();
            let row_height = screen.height() / total_rows.max(1) as f32;
            painter.rect_filled(screen, 1.0, palette.page);
            let header_rect =
                egui::Rect::from_min_size(screen.min, Vec2::new(screen.width(), row_height * 2.0));
            painter.rect_filled(header_rect, 1.0, palette.table_header);
            let col_width = screen.width() / columns as f32;
            let font = FontId::proportional((8.5 * zoom).max(6.5));
            for (col, column) in table.columns.iter().enumerate() {
                let x = screen.min.x + col as f32 * col_width + 3.0;
                painter.text(
                    Pos2::new(x, screen.min.y + row_height * 0.5),
                    egui::Align2::LEFT_CENTER,
                    &column.name,
                    font.clone(),
                    ink,
                );
                painter.text(
                    Pos2::new(x, screen.min.y + row_height * 1.5),
                    egui::Align2::LEFT_CENTER,
                    column.unit.as_deref().unwrap_or(""),
                    FontId::proportional((8.0 * zoom).max(6.0)),
                    palette.result,
                );
            }
            for row in 1..total_rows {
                let y = screen.min.y + row as f32 * row_height;
                painter.hline(screen.x_range(), y, Stroke::new(0.7, palette.table_grid));
            }
            for col in 1..columns {
                let x = screen.min.x + col as f32 * col_width;
                painter.vline(x, screen.y_range(), Stroke::new(0.7, palette.table_grid));
            }
            for (row_index, row) in table.rows.iter().enumerate() {
                for col in 0..table.columns.len() {
                    let value = row.get(col).copied().unwrap_or(0.0);
                    let text = if (value - value.round()).abs() < 1e-9 {
                        format!("{}", value.round() as i64)
                    } else {
                        format!("{value:.4}")
                    };
                    painter.text(
                        Pos2::new(
                            screen.min.x + col as f32 * col_width + 3.0,
                            screen.min.y + (row_index + 2) as f32 * row_height + row_height * 0.5,
                        ),
                        egui::Align2::LEFT_CENTER,
                        text,
                        font.clone(),
                        ink,
                    );
                }
            }
            painter.rect_stroke(
                screen,
                1.0,
                Stroke::new(1.0, palette.table_grid),
                StrokeKind::Inside,
            );
        }
        DocumentRegionKind::SolveBlock { result, .. } => {
            painter.rect_filled(screen, 3.0, palette.solve_panel);
            let border = if matches!(result, Some(Err(_))) {
                palette.error
            } else {
                palette.solve_border
            };
            painter.rect_stroke(screen, 3.0, Stroke::new(1.2, border), StrokeKind::Inside);
            if let Some(visual) = layout.solve_block(region.id) {
                let label_font = FontId::proportional((8.5 * zoom).max(6.5));
                let label_painter = painter;
                for (index, band) in visual.bands.iter().enumerate() {
                    let band_doc = DocRect::new(
                        doc_rect.x + band.rect.x,
                        doc_rect.y + band.rect.y,
                        band.rect.width,
                        band.rect.height,
                    );
                    let band_screen = doc_rect_to_screen(view, band_doc, canvas_min);
                    if index > 0 {
                        let sep_y = band_screen.min.y;
                        painter.line_segment(
                            [
                                Pos2::new(band_screen.min.x, sep_y),
                                Pos2::new(band_screen.max.x, sep_y),
                            ],
                            Stroke::new(0.8, palette.solve_border.gamma_multiply(0.35)),
                        );
                    }
                    // Vertical Prime-style band label, centered in the gutter
                    // and sized so long labels never clip.
                    let label_center_doc = Point {
                        x: doc_rect.x + band.rect.x + visual.label_width * 0.5,
                        y: doc_rect.y + band.rect.y + band.rect.height * 0.5,
                    };
                    let label_center = doc_point_to_screen(view, label_center_doc, canvas_min);
                    let mut job = LayoutJob::default();
                    job.append(
                        band.label,
                        0.0,
                        TextFormat::simple(label_font.clone(), palette.solve_border),
                    );
                    let galley = label_painter.layout_job(job);
                    // `TextShape::new` takes the unrotated top-left corner;
                    // offset it so the rotated anchor sits at the band center.
                    let label_top_left =
                        label_center - Vec2::new(galley.size().x * 0.5, galley.size().y * 0.5);
                    let label_shape =
                        egui::epaint::TextShape::new(label_top_left, galley, palette.solve_border)
                            .with_angle_and_anchor(
                                -std::f32::consts::FRAC_PI_2,
                                egui::Align2::CENTER_CENTER,
                            );
                    painter.add(label_shape);
                    // Clean placeholder indicator in bands that have no math
                    // regions yet, unless the insertion box already marks it.
                    if band.child_ids.is_empty() && insertion_band != Some(band.role) {
                        let content_doc = DocRect::new(
                            doc_rect.x + band.content_rect.x,
                            doc_rect.y + band.content_rect.y,
                            band.content_rect.width,
                            band.content_rect.height,
                        );
                        let content_screen = doc_rect_to_screen(view, content_doc, canvas_min);
                        let side = (12.0 * zoom).max(7.0);
                        let placeholder = egui::Rect::from_center_size(
                            Pos2::new(content_screen.min.x + side * 1.5, content_screen.center().y),
                            Vec2::new(side, (side * 1.35).max(8.0)),
                        );
                        paint_dashed_rect(
                            painter,
                            placeholder,
                            Stroke::new(1.0, palette.placeholder_border),
                            (3.0 * zoom).clamp(1.5, 4.0),
                        );
                    }
                }
            }
        }
        DocumentRegionKind::PageBreak => {
            let y = screen.center().y;
            let points = [Pos2::new(screen.min.x, y), Pos2::new(screen.max.x, y)];
            painter.extend(egui::Shape::dashed_line(
                &points,
                Stroke::new(1.2, palette.selection_border),
                (6.0 * zoom).clamp(3.0, 10.0),
                (4.0 * zoom).clamp(2.0, 8.0),
            ));
            painter.text(
                Pos2::new(screen.max.x - 4.0, y - 2.0),
                egui::Align2::RIGHT_BOTTOM,
                "Page Break",
                FontId::proportional((9.0 * zoom).max(6.5)),
                palette.selection_border,
            );
        }
        DocumentRegionKind::Include { path, status } => {
            let border = if status.is_error() {
                palette.error
            } else if matches!(status, crate::include_sheets::IncludeStatus::Disabled) {
                palette.disabled_ink
            } else {
                palette.area_border
            };
            painter.rect_filled(screen, 2.0, palette.area_band);
            painter.rect_stroke(screen, 2.0, Stroke::new(0.8, border), StrokeKind::Inside);
            painter.text(
                Pos2::new(screen.min.x + 4.0, screen.min.y + 9.0 * zoom.min(1.2)),
                egui::Align2::LEFT_CENTER,
                format!("Included worksheet: {path}"),
                FontId::proportional((8.5 * zoom).max(6.5)),
                border,
            );
            let summary = status.summary();
            let summary = if summary.chars().count() > 64 {
                let clipped: String = summary.chars().take(63).collect();
                format!("{clipped}…")
            } else {
                summary
            };
            painter.text(
                Pos2::new(screen.min.x + 4.0, screen.max.y - 8.0 * zoom.min(1.2)),
                egui::Align2::LEFT_CENTER,
                summary,
                FontId::proportional((7.5 * zoom).max(6.0)),
                if status.is_error() {
                    palette.error
                } else {
                    palette.ink
                },
            );
        }
        DocumentRegionKind::Control { error, .. } => {
            let border = if error.is_some() {
                palette.error
            } else if disabled {
                palette.disabled_ink
            } else {
                palette.control_border
            };
            // Controls live on the white worksheet page and keep a clean
            // paper-appropriate card in both light and dark UI themes, like
            // Mathcad Prime 12's worksheet input controls.
            painter.rect_filled(screen, 4.0, palette.control_surface);
            painter.rect_stroke(screen, 4.0, Stroke::new(1.0, border), StrokeKind::Inside);
        }
    }
}

/// Render an interactive input control as native egui widgets inside its
/// document region rectangle, collecting value changes for incremental
/// recalculation once the paint pass releases the immutable sheet borrow.
#[allow(clippy::too_many_arguments)]
fn render_control_region(
    ui: &mut egui::Ui,
    id: u64,
    control: &ControlRegion,
    error: Option<&str>,
    screen: egui::Rect,
    clip: egui::Rect,
    disabled: bool,
    changes: &mut Vec<ControlChange>,
) {
    let inner = screen.shrink2(Vec2::new(7.0, 4.0));
    let builder = egui::UiBuilder::new()
        .id_salt(("mathcrab-control", id))
        .max_rect(inner)
        .layout(egui::Layout::top_down(egui::Align::Min));
    // Worksheet controls are rendered on the always-light paper surface, so
    // scope a light widget style even when the application chrome is dark.
    let mut control_style = (**ui.style()).clone();
    control_style.visuals = egui::Visuals::light();
    control_style.visuals.panel_fill = Color32::from_rgb(250, 249, 246);
    control_style.visuals.window_fill = Color32::from_rgb(250, 249, 246);
    control_style.visuals.extreme_bg_color = Color32::from_rgb(255, 255, 255);
    control_style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(238, 230, 220);
    control_style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(245, 240, 233);
    control_style.visuals.widgets.inactive.bg_stroke =
        Stroke::new(1.0, Color32::from_rgb(186, 176, 164));
    control_style.visuals.widgets.hovered.bg_stroke =
        Stroke::new(1.0, Color32::from_rgb(217, 86, 15));
    control_style.visuals.selection.bg_fill = Color32::from_rgb(252, 214, 186);
    control_style.visuals.selection.stroke = Stroke::new(1.0, Color32::from_rgb(176, 68, 8));
    let popup_style = control_style.clone();
    ui.scope_builder(builder, |ui| {
        ui.set_style(control_style);
        ui.set_clip_rect(clip);
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 2.0);
        ui.add_enabled_ui(!disabled, |ui| {
            let label_row = |ui: &mut egui::Ui, readout: Option<String>| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(egui::RichText::new(&control.label).strong().size(11.0));
                    if let Some(readout) = readout {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(readout)
                                    .size(10.0)
                                    .color(ui.visuals().weak_text_color()),
                            );
                        });
                    }
                });
            };
            let unit_suffix = |unit: &Option<String>| {
                unit.as_deref()
                    .map(str::trim)
                    .filter(|unit| !unit.is_empty())
                    .map(str::to_string)
            };
            match &control.kind {
                ControlKind::Slider {
                    min,
                    max,
                    step,
                    orientation,
                    value,
                    unit,
                } => {
                    let mut next = *value;
                    let readout = format_control_number(next, unit.as_deref());
                    label_row(ui, Some(readout));
                    let slider = egui::Slider::new(&mut next, *min..=*max)
                        .step_by(if *step > 0.0 { *step } else { 1.0 })
                        .show_value(true)
                        .fixed_decimals(slider_decimals(*step));
                    let response = match orientation {
                        SliderOrientation::Horizontal => {
                            ui.spacing_mut().slider_width = ui.available_width().max(40.0);
                            ui.add(slider)
                        }
                        SliderOrientation::Vertical => {
                            ui.spacing_mut().slider_width =
                                (ui.available_height() - 2.0).clamp(36.0, 160.0);
                            ui.vertical_centered(|ui| ui.add(slider.vertical())).inner
                        }
                    };
                    response.widget_info(|| {
                        egui::WidgetInfo::slider(
                            ui.is_enabled(),
                            next,
                            format!("{} ({})", control.label, control.variable),
                        )
                    });
                    if response.changed() {
                        changes.push(ControlChange::Slider(id, next));
                    }
                }
                ControlKind::CheckBox { checked, as_number } => {
                    let mut next = *checked;
                    let readout = if *as_number {
                        if next { "1" } else { "0" }
                    } else if next {
                        "true"
                    } else {
                        "false"
                    };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let response = ui.checkbox(
                            &mut next,
                            egui::RichText::new(&control.label).strong().size(11.0),
                        );
                        if response.changed() {
                            changes.push(ControlChange::CheckBox(id, next));
                        }
                        ui.label(
                            egui::RichText::new(format!("→ {} = {}", control.variable, readout))
                                .size(10.0)
                                .color(ui.visuals().weak_text_color()),
                        );
                    });
                }
                ControlKind::ComboBox { rows, selected } => {
                    let mut next = *selected;
                    let selected_label = rows.get(next).map_or("(none)".to_string(), |row| {
                        format!(
                            "{}  ·  {}",
                            row.label,
                            format_control_number(row.value, row.unit.as_deref())
                        )
                    });
                    label_row(ui, Some(format!("→ {}", control.variable)));
                    let combo = egui::ComboBox::from_id_salt(("mathcrab-control-combo", id))
                        .selected_text(selected_label.clone())
                        .width(ui.available_width().max(60.0))
                        .popup_style(popup_style.into())
                        .show_ui(ui, |ui| {
                            for (index, row) in rows.iter().enumerate() {
                                let text = format!(
                                    "{}  —  {}",
                                    row.label,
                                    format_control_number(row.value, row.unit.as_deref())
                                );
                                if ui.selectable_value(&mut next, index, text).changed() {
                                    changes.push(ControlChange::ComboBox(id, index));
                                }
                            }
                        });
                    combo.response.widget_info(|| {
                        let mut info = egui::WidgetInfo::new(egui::accesskit::Role::ComboBox);
                        info.enabled = ui.is_enabled();
                        info.label = Some(format!("{} ({})", control.label, control.variable));
                        info.current_text_value = Some(selected_label.clone());
                        info
                    });
                }
                ControlKind::TextBox { text, unit } => {
                    let mut next = text.clone();
                    let readout = unit_suffix(unit)
                        .map(|unit| format!("→ {} [{unit}]", control.variable))
                        .unwrap_or_else(|| format!("→ {}", control.variable));
                    label_row(ui, Some(readout));
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut next)
                            .desired_width(ui.available_width().max(60.0))
                            .hint_text("Enter a number"),
                    );
                    response.widget_info(|| {
                        let mut info = egui::WidgetInfo::text_edit(
                            ui.is_enabled(),
                            next.as_str(),
                            next.as_str(),
                            "Enter a number",
                        );
                        info.label = Some(format!("{} ({})", control.label, control.variable));
                        info
                    });
                    if response.changed() {
                        changes.push(ControlChange::TextBox(id, next));
                    }
                }
                ControlKind::RadioButton { options, selected } => {
                    let mut next = *selected;
                    label_row(ui, Some(format!("→ {}", control.variable)));
                    for (index, option) in options.iter().enumerate() {
                        let text = format!(
                            "{}  —  {}",
                            option.label,
                            format_control_number(option.value, option.unit.as_deref())
                        );
                        let response = ui.radio_value(&mut next, index, text);
                        if response.changed() {
                            changes.push(ControlChange::RadioButton(id, index));
                        }
                    }
                }
            }
            if let Some(error) = error {
                ui.label(
                    egui::RichText::new(format!("⚠ {error}"))
                        .size(9.5)
                        .color(ui.visuals().error_fg_color),
                );
            }
        });
    });
}

fn slider_decimals(step: f64) -> usize {
    if !step.is_finite() || step <= 0.0 {
        return 2;
    }
    if step >= 1.0 {
        0
    } else {
        let decimals = (-step.log10()).ceil().max(0.0) as usize;
        decimals.min(6)
    }
}

fn format_control_number(value: f64, unit: Option<&str>) -> String {
    let normalized = if value == 0.0 { 0.0 } else { value };
    let number = if (normalized - normalized.round()).abs() < 1e-12 {
        format!("{}", normalized.round() as i64)
    } else {
        let text = format!("{normalized:.6}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    match unit.map(str::trim).filter(|unit| !unit.is_empty()) {
        Some(symbol) => format!("{number} {symbol}"),
        None => number,
    }
}

/// Next free region/content id after every region and inline embedded math
/// id currently present in `worksheet`.
fn next_worksheet_content_id(worksheet: &mathcrab_document::Worksheet) -> u64 {
    let mut max_id = 0u64;
    for region in worksheet.evaluation_order() {
        max_id = max_id.max(region.id);
        if let RegionKind::RichText(document) = &region.kind {
            for embedded in document.embedded_math() {
                max_id = max_id.max(embedded.id);
            }
        }
    }
    max_id.saturating_add(1)
}

/// Registers Inter as the UI chrome font. Text styles (buttons, labels,
/// headings) use it; painter text on the worksheet canvas does not.
fn install_ui_font(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let default_proportional = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    fonts.font_data.insert(
        "Inter".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(branding::UI_FONT_TTF)),
    );
    fonts.font_data.insert(
        "LiberationSans-Regular".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            crate::export::FONT_REGULAR_BYTES,
        )),
    );
    fonts.font_data.insert(
        "LiberationSans-Bold".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(crate::export::FONT_BOLD_BYTES)),
    );
    fonts.font_data.insert(
        "LiberationSans-Italic".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            crate::export::FONT_ITALIC_BYTES,
        )),
    );
    fonts.font_data.insert(
        "LiberationSerif-Regular".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            crate::export::MATH_FONT_REGULAR_BYTES,
        )),
    );
    fonts.font_data.insert(
        "LiberationSerif-Bold".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            crate::export::MATH_FONT_BOLD_BYTES,
        )),
    );
    fonts.font_data.insert(
        "LiberationSerif-Italic".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            crate::export::MATH_FONT_ITALIC_BYTES,
        )),
    );
    fonts.font_data.insert(
        "LiberationSerif-BoldItalic".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            crate::export::MATH_FONT_BOLD_ITALIC_BYTES,
        )),
    );
    fonts.font_data.insert(
        "NotoSansMath-Regular".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            crate::export::MATH_FALLBACK_BYTES,
        )),
    );
    let fallbacks = ["LiberationSans-Regular", "NotoSansMath-Regular"]
        .into_iter()
        .chain(default_proportional.iter().map(String::as_str))
        .filter_map(|name| {
            let data = fonts.font_data.get(name)?;
            Some(egui::epaint::text::FontInsert::new(
                name,
                (**data).clone(),
                Vec::new(),
            ))
        })
        .collect();
    ctx.add_font_provider(std::sync::Arc::new(TextFontProvider { fallbacks }));
    let fallback = default_proportional.clone();
    for (family_name, primary, fallback_sans) in [
        (
            MATH_FONT_REGULAR_FAMILY,
            "LiberationSerif-Regular",
            "LiberationSans-Regular",
        ),
        (
            MATH_FONT_ITALIC_FAMILY,
            "LiberationSerif-Italic",
            "LiberationSans-Italic",
        ),
        (
            MATH_FONT_BOLD_FAMILY,
            "LiberationSerif-Bold",
            "LiberationSans-Bold",
        ),
        (
            MATH_FONT_BOLD_ITALIC_FAMILY,
            "LiberationSerif-BoldItalic",
            "LiberationSans-Bold",
        ),
    ] {
        let mut math_chain = vec![
            primary.to_owned(),
            fallback_sans.to_owned(),
            "NotoSansMath-Regular".to_owned(),
        ];
        math_chain.extend(fallback.iter().cloned());
        fonts
            .families
            .insert(egui::FontFamily::Name(family_name.into()), math_chain);
    }
    let mut chain = vec!["Inter".to_owned()];
    chain.extend(default_proportional);
    let family = egui::FontFamily::Name(UI_FONT_FAMILY.into());
    fonts.families.insert(family.clone(), chain);
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|style| {
        for (text_style, font_id) in &mut style.text_styles {
            if *text_style != egui::TextStyle::Monospace {
                font_id.family = family.clone();
            }
        }
    });
}

/// Startup splash state.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Splash {
    Off,
    /// Requested; the artwork is decoded and uploaded on the next frame.
    Pending,
    /// Artwork uploaded; timing starts on the next frame.
    Uploaded,
    /// Shown since this `egui` input time (seconds).
    Since(f64),
}

/// GPU textures for the bundled art, created lazily and cached per theme
/// colour and pixel density.
#[derive(Default)]
struct Art {
    icons: HashMap<(Icon, [u8; 4], u32), egui::TextureHandle>,
    images: HashMap<(u64, u64), egui::TextureHandle>,
    splash: Option<egui::TextureHandle>,
    splash_failed: bool,
}

impl std::fmt::Debug for Art {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Art")
            .field("icon_textures", &self.icons.len())
            .field("splash_loaded", &self.splash.is_some())
            .finish()
    }
}

impl Art {
    /// Texture for `icon` with base strokes in `color`, sized [`ICON_PT`].
    fn icon(
        &mut self,
        ctx: &egui::Context,
        icon: Icon,
        color: Color32,
    ) -> egui::load::SizedTexture {
        let px = (ICON_PT * ctx.pixels_per_point()).round().max(1.0) as u32;
        let rgba = color.to_srgba_unmultiplied();
        let handle = self.icons.entry((icon, rgba, px)).or_insert_with(|| {
            // The bundled set is covered by tests; an empty image keeps the
            // button usable if a future icon ever fails to parse.
            let raster = rasterize(icon, px, rgba).unwrap_or_else(|_| IconRaster {
                size: px,
                rgba_premultiplied: vec![0; (px * px * 4) as usize],
            });
            let image = egui::ColorImage::from_rgba_premultiplied(
                [px as usize, px as usize],
                &raster.rgba_premultiplied,
            );
            ctx.load_texture(
                format!("mathcrab-icon-{}-{px}", icon.name()),
                image,
                egui::TextureOptions::LINEAR,
            )
        });
        egui::load::SizedTexture::new(handle.id(), Vec2::splat(ICON_PT))
    }

    /// Splash artwork texture, decoded on first use.
    fn splash(&mut self, ctx: &egui::Context) -> Option<egui::load::SizedTexture> {
        if self.splash.is_none() && !self.splash_failed {
            match branding::decode_png(SPLASH_PNG) {
                Ok(image) => {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [image.width as usize, image.height as usize],
                        &image.rgba,
                    );
                    let options = egui::TextureOptions {
                        mipmap_mode: Some(egui::TextureFilter::Linear),
                        ..egui::TextureOptions::LINEAR
                    };
                    self.splash = Some(ctx.load_texture("mathcrab-splash", image, options));
                }
                Err(_) => self.splash_failed = true,
            }
        }
        self.splash
            .as_ref()
            .map(egui::load::SizedTexture::from_handle)
    }
}

#[derive(Debug, Clone, Copy)]
struct Palette {
    canvas_bg: Color32,
    page: Color32,
    page_border: Color32,
    ink: Color32,
    stale_ink: Color32,
    region_border: Color32,
    selection_fill: Color32,
    selection_border: Color32,
    editor_selection: Color32,
    caret: Color32,
    result: Color32,
    stale: Color32,
    error: Color32,
    error_fill: Color32,
    focus: Color32,
    status_error: Color32,
    status_success: Color32,
    /// Panel/toolbar background (warm neutral).
    chrome: Color32,
    /// Dialog and menu background.
    chrome_raised: Color32,
    /// Background of selected buttons and text selections in the UI.
    accent_fill: Color32,
    /// Fainter accent wash under the pointer.
    accent_hover: Color32,
    /// Quiet accent hairline around hovered controls and under the Ribbon tabs.
    accent_line: Color32,
    /// Links and accent text; readable on `chrome` and `accent_fill`.
    accent_text: Color32,
    /// Soft drop shadow under worksheet pages.
    page_shadow: Color32,
    /// Fine layout-grid lines on the page.
    grid_minor: Color32,
    /// Every fifth grid line (one inch).
    grid_major: Color32,
    /// Upright Mathcad blue for physical units (`TextRole::Unit`).
    unit_ink: Color32,
    /// Crisp brand-orange border for an actively edited math region.
    active_math_border: Color32,
    /// Soft brand-orange fill for structural selection (`Space` expansion).
    struct_selection_fill: Color32,
    /// Border color for unfilled placeholder slot boxes (`TextRole::Placeholder`).
    placeholder_border: Color32,
    /// Draft View right-side non-printable scratch gutter fill.
    draft_gutter: Color32,
    /// Collapsible area header band fill.
    area_band: Color32,
    /// Collapsible area / region border ink.
    area_border: Color32,
    /// Input table header row fill.
    table_header: Color32,
    /// Input table grid line ink.
    table_grid: Color32,
    /// Solve block container fill.
    solve_panel: Color32,
    /// Solve block container border ink.
    solve_border: Color32,
    /// Dimmed ink for disabled regions.
    disabled_ink: Color32,
    /// Paper-resident input-control card surface (light in both UI themes).
    control_surface: Color32,
    /// Paper-resident input-control card border ink.
    control_border: Color32,
}

impl Palette {
    fn for_theme(dark: bool) -> Self {
        if dark {
            Self {
                canvas_bg: Color32::from_rgb(28, 30, 34),
                page: Color32::from_rgb(246, 244, 238),
                page_border: Color32::from_rgb(90, 92, 98),
                ink: Color32::from_rgb(24, 26, 30),
                stale_ink: Color32::from_rgba_unmultiplied(24, 26, 30, 120),
                region_border: Color32::from_rgba_unmultiplied(60, 70, 90, 70),
                selection_fill: Color32::from_rgba_unmultiplied(242, 107, 29, 36),
                selection_border: Color32::from_rgb(242, 107, 29),
                editor_selection: Color32::from_rgba_unmultiplied(242, 107, 29, 80),
                caret: Color32::from_rgb(196, 78, 10),
                result: Color32::from_rgb(24, 26, 30),
                stale: Color32::from_rgb(170, 110, 20),
                error: Color32::from_rgb(190, 40, 40),
                error_fill: Color32::from_rgb(255, 230, 230),
                focus: Color32::from_rgb(255, 140, 70),
                status_error: Color32::from_rgb(255, 150, 150),
                status_success: Color32::from_rgb(130, 235, 165),
                chrome: Color32::from_rgb(30, 30, 33),
                chrome_raised: Color32::from_rgb(38, 38, 42),
                accent_fill: Color32::from_rgb(110, 50, 15),
                accent_hover: Color32::from_rgb(68, 46, 34),
                accent_line: Color32::from_rgb(140, 72, 34),
                accent_text: Color32::from_rgb(255, 140, 70),
                page_shadow: Color32::from_black_alpha(110),
                grid_minor: Color32::from_rgba_unmultiplied(120, 105, 90, 30),
                grid_major: Color32::from_rgba_unmultiplied(120, 105, 90, 58),
                unit_ink: Color32::from_rgb(0x00, 0x00, 0x8b),
                active_math_border: Color32::from_rgb(217, 86, 15),
                struct_selection_fill: Color32::from_rgba_unmultiplied(242, 107, 29, 56),
                placeholder_border: Color32::from_rgb(217, 86, 15),
                draft_gutter: Color32::from_rgba_unmultiplied(190, 180, 160, 38),
                area_band: Color32::from_rgb(232, 230, 224),
                area_border: Color32::from_rgb(120, 126, 138),
                table_header: Color32::from_rgb(240, 232, 222),
                table_grid: Color32::from_rgb(150, 156, 168),
                solve_panel: Color32::from_rgb(245, 239, 230),
                solve_border: Color32::from_rgb(166, 98, 52),
                disabled_ink: Color32::from_rgba_unmultiplied(90, 94, 102, 150),
                control_surface: Color32::from_rgb(250, 249, 246),
                control_border: Color32::from_rgb(150, 156, 168),
            }
        } else {
            Self {
                canvas_bg: Color32::from_rgb(226, 228, 232),
                page: Color32::from_rgb(255, 254, 250),
                page_border: Color32::from_rgb(170, 174, 182),
                ink: Color32::from_rgb(20, 22, 26),
                stale_ink: Color32::from_rgba_unmultiplied(20, 22, 26, 110),
                region_border: Color32::from_rgba_unmultiplied(60, 70, 90, 55),
                selection_fill: Color32::from_rgba_unmultiplied(242, 107, 29, 28),
                selection_border: Color32::from_rgb(217, 86, 15),
                editor_selection: Color32::from_rgba_unmultiplied(242, 107, 29, 70),
                caret: Color32::from_rgb(196, 78, 10),
                result: Color32::from_rgb(20, 22, 26),
                stale: Color32::from_rgb(160, 100, 20),
                error: Color32::from_rgb(180, 30, 30),
                error_fill: Color32::from_rgb(255, 230, 230),
                focus: Color32::from_rgb(196, 78, 10),
                status_error: Color32::from_rgb(175, 30, 30),
                status_success: Color32::from_rgb(20, 115, 60),
                chrome: Color32::from_rgb(247, 245, 242),
                chrome_raised: Color32::from_rgb(252, 251, 249),
                accent_fill: Color32::from_rgb(252, 222, 200),
                accent_hover: Color32::from_rgb(252, 235, 221),
                accent_line: Color32::from_rgb(240, 178, 136),
                accent_text: Color32::from_rgb(176, 68, 8),
                page_shadow: Color32::from_black_alpha(45),
                grid_minor: Color32::from_rgba_unmultiplied(120, 105, 90, 26),
                grid_major: Color32::from_rgba_unmultiplied(120, 105, 90, 50),
                unit_ink: Color32::from_rgb(0x00, 0x00, 0x8b),
                active_math_border: Color32::from_rgb(217, 86, 15),
                struct_selection_fill: Color32::from_rgba_unmultiplied(242, 107, 29, 56),
                placeholder_border: Color32::from_rgb(217, 86, 15),
                draft_gutter: Color32::from_rgba_unmultiplied(150, 140, 120, 30),
                area_band: Color32::from_rgb(240, 238, 232),
                area_border: Color32::from_rgb(140, 148, 162),
                table_header: Color32::from_rgb(247, 238, 229),
                table_grid: Color32::from_rgb(160, 168, 182),
                solve_panel: Color32::from_rgb(253, 248, 242),
                solve_border: Color32::from_rgb(166, 98, 52),
                disabled_ink: Color32::from_rgba_unmultiplied(120, 124, 132, 170),
                control_surface: Color32::from_rgb(250, 249, 246),
                control_border: Color32::from_rgb(150, 156, 168),
            }
        }
    }
}

/// Paint the layout grid inside a page's content box (`content`, in stacked
/// document coordinates). Lines are anchored at the page origin so they line
/// up with [`snap_to_grid`]; minor lines drop out when zoomed far out.
fn paint_page_grid(
    painter: &egui::Painter,
    view: &ViewState,
    page_origin: Point,
    content: DocRect,
    canvas_min: Pos2,
    palette: Palette,
    size: GridSize,
) {
    if content.width <= 0.0 || content.height <= 0.0 {
        return;
    }
    let Some(step) = grid_step_for_size(view.zoom(), size) else {
        return;
    };
    let spacing = page_presentation::grid_spacing_pt(size);
    let major = page_presentation::major_grid_step(size);
    let screen = doc_rect_to_screen(view, content, canvas_min);
    let visible = screen.intersect(painter.clip_rect());
    if !visible.is_positive() {
        return;
    }
    let lines = |start: f32, end: f32, origin: f32| {
        let first = ((start - origin) / spacing).ceil() as i32;
        let last = ((end - origin) / spacing).floor() as i32;
        (first..=last).filter(move |index| index % step == 0)
    };
    let color = |index: i32| {
        if index % major == 0 {
            palette.grid_major
        } else {
            palette.grid_minor
        }
    };
    for index in lines(content.x, content.right(), page_origin.x) {
        let x = doc_point_to_screen(
            view,
            Point {
                x: page_origin.x + index as f32 * spacing,
                y: content.y,
            },
            canvas_min,
        )
        .x;
        if x < visible.min.x - 1.0 || x > visible.max.x + 1.0 {
            continue;
        }
        painter.vline(x, visible.y_range(), Stroke::new(1.0, color(index)));
    }
    for index in lines(content.y, content.bottom(), page_origin.y) {
        let y = doc_point_to_screen(
            view,
            Point {
                x: content.x,
                y: page_origin.y + index as f32 * spacing,
            },
            canvas_min,
        )
        .y;
        if y < visible.min.y - 1.0 || y > visible.max.y + 1.0 {
            continue;
        }
        painter.hline(visible.x_range(), y, Stroke::new(1.0, color(index)));
    }
}

/// Which standard grid lines to draw at `zoom`: every line, only the major
/// (inch) lines, or none when even those would be closer than
/// [`MIN_GRID_SCREEN_PX`].
#[allow(dead_code)]
fn grid_step(zoom: f32) -> Option<i32> {
    let spacing_px = GRID_PT * zoom;
    if spacing_px >= MIN_GRID_SCREEN_PX {
        Some(1)
    } else if spacing_px * GRID_MAJOR_EVERY as f32 >= MIN_GRID_SCREEN_PX {
        Some(GRID_MAJOR_EVERY)
    } else {
        None
    }
}

fn grid_step_for_size(zoom: f32, size: GridSize) -> Option<i32> {
    page_presentation::grid_line_step(zoom, size, MIN_GRID_SCREEN_PX)
}

/// Outline `rect` with a dashed stroke (insertion placeholder).
fn paint_dashed_rect(painter: &egui::Painter, rect: egui::Rect, stroke: Stroke, dash: f32) {
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    painter.extend(egui::Shape::dashed_line(&corners, stroke, dash, dash));
}

/// Snap a page-local position to the nearest grid point that keeps an
/// insertion placeholder on the page.
fn format_thickness(thickness: f32) -> String {
    if (thickness.fract()).abs() < 1e-6 {
        format!("{} pt", thickness as i32)
    } else {
        format!("{thickness:.1} pt")
    }
}

fn number_style_label(style: NumberStyle) -> &'static str {
    match style {
        NumberStyle::General => "General",
        NumberStyle::Decimal => "Decimal",
        NumberStyle::Scientific => "Scientific",
        NumberStyle::Engineering => "Engineering",
        NumberStyle::Fraction => "Fraction",
        NumberStyle::Percent => "Percent",
    }
}

fn radix_label(radix: Radix) -> &'static str {
    match radix {
        Radix::Decimal => "Dec",
        Radix::Binary => "Bin",
        Radix::Octal => "Oct",
        Radix::Hexadecimal => "Hex",
    }
}

fn complex_label(display: ComplexDisplay) -> &'static str {
    match display {
        ComplexDisplay::CartesianI => "i",
        ComplexDisplay::CartesianJ => "j",
        ComplexDisplay::PolarRadians => "Polar rad",
        ComplexDisplay::PolarPiRadians => "Polar pi",
        ComplexDisplay::PolarDegrees => "Polar deg",
    }
}

fn ensure_plot_trace(plot: &mut PlotRegion, index: usize) -> &mut mathcrab_plot::TraceSpec {
    while plot.plot.traces.len() <= index {
        plot_add_trace(plot);
    }
    &mut plot.plot.traces[index]
}

fn toggle_axis_log_scale(axis: &mut mathcrab_plot::AxisSpec) {
    if axis.scale == AxisScale::Log10 {
        axis.scale = AxisScale::Linear;
        return;
    }
    axis.scale = AxisScale::Log10;
    if axis.min.is_none_or(|min| !min.is_finite() || min <= 0.0) {
        axis.min = Some(0.01);
    }
    if axis
        .max
        .is_none_or(|max| !max.is_finite() || max <= 0.0 || axis.min.is_some_and(|min| max <= min))
    {
        axis.max = Some(10.0);
    }
}

fn snap_to_grid(
    worksheet: &mathcrab_document::Worksheet,
    page: usize,
    pos: mathcrab_document::Position,
) -> mathcrab_document::Position {
    let spacing = page_presentation::grid_spacing_pt(worksheet.page_presentation.grid_size);
    let snap = |value: f32| {
        if value.is_finite() {
            (value / spacing).round() * spacing
        } else {
            0.0
        }
    };
    clamp_position_to_page(
        worksheet,
        page,
        mathcrab_document::Position {
            x: snap(pos.x),
            y: snap(pos.y),
        },
        crate::domain::Size {
            width: INSERTION_BOX.width,
            height: INSERTION_BOX.height,
        },
    )
}

fn resize_handle_doc_rect(rect: DocRect) -> DocRect {
    // Sit at the outer bottom-right corner of the padded selection border so
    // the handle never overlaps trailing characters like `= 25 m`.
    DocRect::new(
        rect.right() - RESIZE_HANDLE_SIZE * 0.25,
        rect.bottom() - RESIZE_HANDLE_SIZE * 0.25,
        RESIZE_HANDLE_SIZE,
        RESIZE_HANDLE_SIZE,
    )
}

fn resize_handle_grab_doc_rect(rect: DocRect) -> DocRect {
    let handle = resize_handle_doc_rect(rect);
    DocRect::new(
        handle.x - RESIZE_HANDLE_GRAB_PAD,
        handle.y - RESIZE_HANDLE_GRAB_PAD,
        handle.width + 2.0 * RESIZE_HANDLE_GRAB_PAD,
        handle.height + 2.0 * RESIZE_HANDLE_GRAB_PAD,
    )
}

fn doc_point_to_screen(view: &ViewState, point: Point, canvas_min: Pos2) -> Pos2 {
    let screen = view.doc_to_screen(point);
    Pos2::new(canvas_min.x + screen.x, canvas_min.y + screen.y)
}

fn doc_rect_to_screen(view: &ViewState, rect: DocRect, canvas_min: Pos2) -> egui::Rect {
    let origin = doc_point_to_screen(
        view,
        Point {
            x: rect.x,
            y: rect.y,
        },
        canvas_min,
    );
    let size = Vec2::new(
        (rect.width * view.zoom()).max(0.0),
        (rect.height * view.zoom()).max(0.0),
    );
    egui::Rect::from_min_size(origin, size)
}

fn local_rect_to_screen(
    view: &ViewState,
    local: DocRect,
    origin: Point,
    canvas_min: Pos2,
) -> egui::Rect {
    let doc_origin = doc_point_to_screen(
        view,
        Point {
            x: origin.x + local.x,
            y: origin.y + local.y,
        },
        canvas_min,
    );
    egui::Rect::from_min_size(
        doc_origin,
        Vec2::new(
            (local.width * view.zoom()).max(0.0),
            (local.height * view.zoom()).max(0.0),
        ),
    )
}

fn plot_color32(color: PlotColor) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r, color.g, color.b, color.a)
}

fn plot_stroke_to_egui(stroke: mathcrab_plot::Stroke, zoom: f32) -> Stroke {
    Stroke::new(
        ((stroke.thickness as f32) * zoom).max(0.5),
        plot_color32(stroke.color),
    )
}

fn paint_plot_polyline(
    painter: &egui::Painter,
    points: &[Pos2],
    stroke: Stroke,
    dash: Option<&[f64]>,
    thickness: f32,
    zoom: f32,
) {
    if points.len() < 2 {
        return;
    }
    let Some(pattern) = dash else {
        painter.add(egui::Shape::line(points.to_vec(), stroke));
        return;
    };
    let thickness = thickness.max(0.25);
    let screen_pattern: Vec<f32> = pattern
        .iter()
        .map(|value| (*value as f32 * thickness * zoom).max(0.5))
        .collect();
    if screen_pattern.is_empty() || !screen_pattern.len().is_multiple_of(2) {
        painter.add(egui::Shape::line(points.to_vec(), stroke));
        return;
    }
    let mut pattern_index = 0usize;
    let mut remaining = screen_pattern[0];
    let mut drawing = true;
    for pair in points.windows(2) {
        let mut start = pair[0];
        let end = pair[1];
        let mut remaining_segment = (end - start).length();
        if remaining_segment <= f32::EPSILON {
            continue;
        }
        let direction = (end - start) / remaining_segment;
        while remaining_segment > f32::EPSILON {
            let step = remaining.min(remaining_segment);
            let next = start + direction * step;
            if drawing {
                painter.line_segment([start, next], stroke);
            }
            start = next;
            remaining_segment -= step;
            remaining -= step;
            if remaining <= 1.0e-3 {
                pattern_index = (pattern_index + 1) % screen_pattern.len();
                remaining = screen_pattern[pattern_index];
                drawing = pattern_index.is_multiple_of(2);
            }
        }
    }
}

fn paint_plot_symbol(
    painter: &egui::Painter,
    center: Pos2,
    symbol: PlotSymbolKind,
    size: f32,
    color: Color32,
    zoom: f32,
) {
    let half = (size * zoom).max(0.8);
    match symbol {
        PlotSymbolKind::Circle => {
            painter.circle_filled(center, half, color);
        }
        PlotSymbolKind::Square => {
            painter.rect_filled(
                egui::Rect::from_center_size(center, Vec2::splat(half * 2.0)),
                0.0,
                color,
            );
        }
        PlotSymbolKind::Diamond => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    center + Vec2::new(0.0, -half),
                    center + Vec2::new(half, 0.0),
                    center + Vec2::new(0.0, half),
                    center + Vec2::new(-half, 0.0),
                ],
                color,
                Stroke::NONE,
            ));
        }
        PlotSymbolKind::Triangle => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    center + Vec2::new(0.0, -half),
                    center + Vec2::new(half, half),
                    center + Vec2::new(-half, half),
                ],
                color,
                Stroke::NONE,
            ));
        }
        PlotSymbolKind::Cross => {
            let r = half * 0.8;
            let stroke = Stroke::new((0.8 * zoom).max(0.75), color);
            painter.line_segment(
                [center + Vec2::new(-r, -r), center + Vec2::new(r, r)],
                stroke,
            );
            painter.line_segment(
                [center + Vec2::new(-r, r), center + Vec2::new(r, -r)],
                stroke,
            );
        }
        PlotSymbolKind::Plus => {
            let r = half * 0.8;
            let stroke = Stroke::new((0.8 * zoom).max(0.75), color);
            painter.line_segment(
                [center + Vec2::new(-r, 0.0), center + Vec2::new(r, 0.0)],
                stroke,
            );
            painter.line_segment(
                [center + Vec2::new(0.0, -r), center + Vec2::new(0.0, r)],
                stroke,
            );
        }
    }
}

/// Paint a committed plot field expression with the math typesetter, scaling
/// it down to fit the available width. Returns `false` when the field is not
/// parseable as a single expression so the caller can fall back to plain text.
#[allow(clippy::too_many_arguments)]
fn paint_plot_field_typeset(
    painter: &egui::Painter,
    canvas_min: Pos2,
    view: &ViewState,
    palette: Palette,
    shaper: &EguiShaper<'_>,
    screen_rect: egui::Rect,
    field_top_left_doc: Point,
    field_size: (f32, f32),
    text_offset: f32,
    text: &str,
    font_size: f32,
    color: Color32,
) -> bool {
    let Ok(expr) = mathcrab_plot::parse_expression(text) else {
        return false;
    };
    let mut style = LayoutStyle::new(font_size);
    let mut layout = layout_with_shaper(&expr, &style, shaper);
    let available_width = (field_size.0 - text_offset - 3.0).max(4.0);
    if layout.width().0 > available_width && layout.width().0 > 0.0 {
        let scale = (available_width / layout.width().0).clamp(0.45, 1.0);
        let scaled_size = (font_size * scale).max(5.0);
        style = LayoutStyle::new(scaled_size);
        layout = layout_with_shaper(&expr, &style, shaper);
    }
    let layout_height = layout.height().0.max(font_size * 0.8);
    let origin = Point {
        x: field_top_left_doc.x + text_offset,
        y: field_top_left_doc.y + (field_size.1 - layout_height) * 0.5,
    };
    let ops = layout_to_draw_ops(&layout, origin);
    let is_unit = |name: &str| mathcrab_core::lookup_unit_info(name).is_some();
    let clipped = painter.with_clip_rect(screen_rect);
    paint_draw_ops(
        &clipped,
        canvas_min,
        view,
        &ops,
        palette,
        DrawOpPaintStyle {
            override_color: Some(color),
            is_unit: &is_unit,
            embedded_eval: None,
        },
    );
    true
}

fn paint_plot_scene(
    painter: &egui::Painter,
    canvas_min: Pos2,
    view: &ViewState,
    render: &PlotRenderData,
    content_origin: Point,
) {
    let zoom = view.zoom();
    for op in &render.scene.ops {
        match op {
            PlotDrawOp::Polyline { points, stroke } => {
                let screen_points: Vec<Pos2> = points
                    .iter()
                    .map(|point| {
                        doc_point_to_screen(
                            view,
                            Point {
                                x: content_origin.x + point.x as f32,
                                y: content_origin.y + point.y as f32,
                            },
                            canvas_min,
                        )
                    })
                    .collect();
                let pattern = stroke.line_style.dash_pattern();
                paint_plot_polyline(
                    painter,
                    &screen_points,
                    plot_stroke_to_egui(*stroke, zoom),
                    (!pattern.is_empty()).then_some(pattern),
                    stroke.thickness as f32,
                    zoom,
                );
            }
            PlotDrawOp::Point {
                center,
                symbol,
                size,
                color,
            } => {
                let screen = doc_point_to_screen(
                    view,
                    Point {
                        x: content_origin.x + center.x as f32,
                        y: content_origin.y + center.y as f32,
                    },
                    canvas_min,
                );
                paint_plot_symbol(
                    painter,
                    screen,
                    *symbol,
                    *size as f32,
                    plot_color32(*color),
                    zoom,
                );
            }
            PlotDrawOp::Bar { rect, color } => {
                let doc_rect = DocRect::new(
                    content_origin.x + rect.x as f32,
                    content_origin.y + rect.y as f32,
                    rect.width as f32,
                    rect.height as f32,
                );
                let screen = doc_rect_to_screen(view, doc_rect, canvas_min);
                painter.rect_filled(screen, 0.0, plot_color32(*color));
            }
            PlotDrawOp::Marker { from, to, stroke } | PlotDrawOp::Line { from, to, stroke } => {
                let a = doc_point_to_screen(
                    view,
                    Point {
                        x: content_origin.x + from.x as f32,
                        y: content_origin.y + from.y as f32,
                    },
                    canvas_min,
                );
                let b = doc_point_to_screen(
                    view,
                    Point {
                        x: content_origin.x + to.x as f32,
                        y: content_origin.y + to.y as f32,
                    },
                    canvas_min,
                );
                let pattern = stroke.line_style.dash_pattern();
                paint_plot_polyline(
                    painter,
                    &[a, b],
                    plot_stroke_to_egui(*stroke, zoom),
                    (!pattern.is_empty()).then_some(pattern),
                    stroke.thickness as f32,
                    zoom,
                );
            }
            PlotDrawOp::Polygon {
                points,
                fill,
                stroke,
            } => {
                let screen_points: Vec<Pos2> = points
                    .iter()
                    .map(|point| {
                        doc_point_to_screen(
                            view,
                            Point {
                                x: content_origin.x + point.x as f32,
                                y: content_origin.y + point.y as f32,
                            },
                            canvas_min,
                        )
                    })
                    .collect();
                if screen_points.len() < 3 {
                    continue;
                }
                let fill_color = plot_color32(*fill);
                let mut mesh = egui::Mesh::default();
                for &point in &screen_points {
                    mesh.colored_vertex(point, fill_color);
                }
                for index in 1..screen_points.len() - 1 {
                    mesh.add_triangle(0, index as u32, index as u32 + 1);
                }
                painter.add(egui::Shape::mesh(mesh));
                if let Some(stroke) = stroke {
                    painter.add(egui::Shape::closed_line(
                        screen_points,
                        plot_stroke_to_egui(*stroke, zoom),
                    ));
                }
            }
            PlotDrawOp::Rect { rect, fill, stroke } => {
                let doc_rect = DocRect::new(
                    content_origin.x + rect.x as f32,
                    content_origin.y + rect.y as f32,
                    rect.width as f32,
                    rect.height as f32,
                );
                let screen = doc_rect_to_screen(view, doc_rect, canvas_min);
                if let Some(fill) = fill {
                    painter.rect_filled(screen, 0.0, plot_color32(*fill));
                }
                if let Some(stroke) = stroke {
                    painter.rect_stroke(
                        screen,
                        0.0,
                        plot_stroke_to_egui(*stroke, zoom),
                        StrokeKind::Inside,
                    );
                }
            }
            PlotDrawOp::Text {
                position,
                text,
                color,
                font_size,
                anchor,
                rotation_deg,
            } => {
                if text.is_empty() {
                    continue;
                }
                let screen = doc_point_to_screen(
                    view,
                    Point {
                        x: content_origin.x + position.x as f32,
                        y: content_origin.y + position.y as f32,
                    },
                    canvas_min,
                );
                let font_size = ((*font_size as f32) * zoom).max(1.0);
                let color = plot_color32(*color);
                let job = LayoutJob::simple_singleline(
                    text.clone(),
                    FontId::proportional(font_size),
                    color,
                );
                let galley = painter.layout_job(job);
                let size = galley.size();
                let horizontal_offset = match anchor {
                    TextAnchor::Start => 0.0,
                    TextAnchor::Middle => -size.x * 0.5,
                    TextAnchor::End => -size.x,
                };
                if rotation_deg.abs() > 1.0e-6 {
                    let top_left = Pos2::new(screen.x - size.x * 0.5, screen.y - size.y * 0.5);
                    let shape = egui::epaint::TextShape::new(top_left, galley, color)
                        .with_angle_and_anchor(
                            (*rotation_deg as f32).to_radians(),
                            egui::Align2::CENTER_CENTER,
                        );
                    painter.add(shape);
                } else {
                    let top_left = Pos2::new(screen.x + horizontal_offset, screen.y - size.y * 0.8);
                    painter.galley(top_left, galley, color);
                }
            }
        }
    }
}

struct DrawOpPaintStyle<'a> {
    override_color: Option<Color32>,
    is_unit: &'a dyn Fn(&str) -> bool,
    embedded_eval: Option<(&'a str, Color32)>,
}

fn paint_draw_ops(
    painter: &egui::Painter,
    canvas_min: Pos2,
    view: &ViewState,
    ops: &[DrawOp],
    palette: Palette,
    style: DrawOpPaintStyle<'_>,
) {
    let DrawOpPaintStyle {
        override_color,
        is_unit,
        mut embedded_eval,
    } = style;
    let zoom = view.zoom();
    let stroke_ink = override_color.unwrap_or(palette.ink);
    let mut seen_eval_eq = false;
    for op in ops {
        match op {
            DrawOp::TextRun {
                origin,
                baseline,
                text,
                font_size,
                italic,
                bold,
                muted,
                rotation_deg,
                ..
            } => {
                if text.is_empty() {
                    continue;
                }
                let size = (*font_size * zoom).max(1.0);
                let screen_origin = doc_point_to_screen(view, *origin, canvas_min);
                let baseline_y = doc_point_to_screen(
                    view,
                    Point {
                        x: origin.x,
                        y: *baseline,
                    },
                    canvas_min,
                )
                .y;
                let role = op.text_role(Some(is_unit)).unwrap_or(TextRole::Operator);
                if role == TextRole::Placeholder {
                    let side = (size * 0.62).max(5.0);
                    let rect = egui::Rect::from_min_size(
                        Pos2::new(screen_origin.x + 1.0, baseline_y - side * 0.88),
                        Vec2::splat(side),
                    );
                    painter.rect_filled(
                        rect,
                        1.0,
                        palette.struct_selection_fill.gamma_multiply(0.35),
                    );
                    paint_dashed_rect(
                        painter,
                        rect,
                        Stroke::new(1.0, override_color.unwrap_or(palette.placeholder_border)),
                        (2.0 * zoom).clamp(1.5, 3.5),
                    );
                    continue;
                }
                let is_embedded_eval_run = if seen_eval_eq
                    && !*italic
                    && let Some((eval_str, _)) = embedded_eval
                    && text == eval_str
                {
                    true
                } else {
                    false
                };
                if text == "=" && !*italic {
                    seen_eval_eq = true;
                }
                let bold_italic_unit = *italic && *bold;
                let run_color = if is_embedded_eval_run {
                    embedded_eval.take().map_or(palette.result, |(_, c)| c)
                } else if let Some(color) = override_color {
                    color
                } else if role == TextRole::Unit || bold_italic_unit {
                    palette.unit_ink
                } else if matches!(text.as_str(), "π" | "∞" | "τ") {
                    Color32::from_rgb(0x55, 0x6b, 0x2f)
                } else {
                    palette.ink
                };
                let font = FontId::new(size, math_font_family(*bold, *italic));
                let mut format = TextFormat::simple(font, run_color);
                format.italics = false;
                let mut job = LayoutJob::default();
                job.append(text, 0.0, format);
                let galley = painter.layout_job(job);
                let baseline_offset = *font_size * crate::export::MATH_FONT_ASCENT_RATIO * zoom;
                let pos = Pos2::new(screen_origin.x, baseline_y - baseline_offset);
                if rotation_deg.abs() > 1.0e-6 {
                    // Rotated runs (matrix column indices) carry their box
                    // center in `origin`; rotate the galley about its center.
                    let top_left = Pos2::new(
                        screen_origin.x - galley.size().x / 2.0,
                        screen_origin.y - galley.size().y / 2.0,
                    );
                    let mut shape = egui::epaint::TextShape::new(top_left, galley, run_color)
                        .with_angle_and_anchor(
                            rotation_deg.to_radians(),
                            egui::Align2::CENTER_CENTER,
                        )
                        .with_override_text_color(run_color);
                    if *muted {
                        shape = shape.with_opacity_factor(0.6);
                    }
                    painter.add(shape);
                } else if *muted {
                    let shape = egui::epaint::TextShape::new(pos, galley, run_color)
                        .with_opacity_factor(0.6)
                        .with_override_text_color(run_color);
                    painter.add(shape);
                } else {
                    painter.galley(pos, galley, run_color);
                }
            }
            DrawOp::Rule { rect } => {
                let screen = doc_rect_to_screen(view, *rect, canvas_min);
                painter.rect_filled(screen, 0.0, stroke_ink);
            }
            DrawOp::Line { from, to, width } => {
                let from = doc_point_to_screen(view, *from, canvas_min);
                let to = doc_point_to_screen(view, *to, canvas_min);
                painter.line_segment(
                    [from, to],
                    Stroke::new((*width * zoom).max(0.5), stroke_ink),
                );
            }
            DrawOp::Polyline {
                points,
                closed,
                width,
            } => {
                let mut screen_points: Vec<Pos2> = points
                    .iter()
                    .map(|point| doc_point_to_screen(view, *point, canvas_min))
                    .collect();
                if *closed
                    && screen_points.len() >= 2
                    && screen_points.first() != screen_points.last()
                {
                    screen_points.push(screen_points[0]);
                }
                if screen_points.len() >= 2 {
                    painter.line(
                        screen_points,
                        Stroke::new((*width * zoom).max(0.5), stroke_ink),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::EvalOutcome;
    use mathcrab_core::{BinOp, Expr, Statement};
    use mathcrab_document::{Position, RegionKind, Worksheet, to_mcrab_string};
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

    fn temp_path(label: &str) -> PathBuf {
        let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "mathcrab-app-ui-{}-{label}-{id}.mcrab",
            std::process::id()
        ))
    }

    fn synthetic_worksheet() -> Worksheet {
        let mut ws = Worksheet::new("Synthetic");
        ws.add(
            Position { x: 72.0, y: 72.0 },
            RegionKind::Math(Statement::Define {
                name: "F".into(),
                expr: Expr::Number(4.0),
            }),
        );
        ws.add(
            Position { x: 72.0, y: 120.0 },
            RegionKind::Math(Statement::Evaluate(Expr::Binary {
                op: BinOp::Div,
                lhs: Box::new(Expr::Ident("F".into())),
                rhs: Box::new(Expr::Number(2.0)),
            })),
        );
        ws.add(
            Position { x: 72.0, y: 184.0 },
            RegionKind::Text("Plain worksheet text".into()),
        );
        ws
    }

    #[test]
    fn startup_opens_fixture_and_reports_malformed_files() {
        let path = temp_path("fixture");
        fs::write(&path, to_mcrab_string(&synthetic_worksheet()).unwrap()).unwrap();
        let app = MathcrabApp::with_preferences_path(
            StartupOptions {
                open: Some(path.clone()),
            },
            None,
        );
        assert_eq!(app.sheet().regions.len(), 3);
        assert!(app.status_error().is_none());
        assert!(app.document().window_title().contains("fixture"));

        let bad = temp_path("bad");
        fs::write(&bad, b"not json").unwrap();
        let app = MathcrabApp::with_preferences_path(
            StartupOptions {
                open: Some(bad.clone()),
            },
            None,
        );
        assert_eq!(app.sheet().regions.len(), 0);
        assert!(app.status_error().is_some());
        assert!(app.document().window_title().contains("Untitled"));
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(bad);
    }

    #[test]
    fn opening_bad_file_keeps_previous_document_and_drop_handles_extensions() {
        let path = temp_path("keep");
        fs::write(&path, to_mcrab_string(&synthetic_worksheet()).unwrap()).unwrap();
        let mut app = MathcrabApp::with_preferences_path(StartupOptions::default(), None);
        assert!(app.open_path(&path));
        let error = temp_path("missing");
        assert!(!app.open_path(&error));
        assert_eq!(app.sheet().regions.len(), 3);
        assert!(app.status_error().unwrap().contains("Failed to open"));

        app.drop_path(Path::new("notes.txt"));
        assert!(
            app.status_error()
                .unwrap()
                .contains("Unsupported dropped file")
        );
        app.drop_path(&path);
        assert!(app.status_error().is_none());
        app.new_blank();
        assert_eq!(app.sheet().regions.len(), 0);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn zoom_preference_is_persisted() {
        let dir = std::env::temp_dir().join(format!(
            "mathcrab-app-prefs-ui-{}-{}",
            std::process::id(),
            NEXT_FILE.fetch_add(1, Ordering::Relaxed)
        ));
        let path = dir.join("preferences.conf");
        let mut app =
            MathcrabApp::with_preferences_path(StartupOptions::default(), Some(path.clone()));
        let expected_zoom =
            (crate::view_model::DEFAULT_ZOOM * 1.5).min(crate::view_model::MAX_ZOOM);
        app.zoom_from_center(1.5);
        assert!((app.preferences().zoom - expected_zoom).abs() < 1e-4);
        let loaded = load_preferences(&path);
        assert!((loaded.zoom - expected_zoom).abs() < 1e-4);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn grid_thins_out_when_zoomed_out() {
        assert_eq!(grid_step(1.0), Some(1));
        assert_eq!(grid_step(4.0), Some(1));
        // 14.4 pt × 0.25 = 3.6 px: only the one-inch lines remain.
        assert_eq!(grid_step(0.25), Some(GRID_MAJOR_EVERY));
        assert_eq!(grid_step(0.05), None);
    }

    #[test]
    fn grid_and_page_tokens_are_subtle_on_the_page() {
        for dark in [false, true] {
            let palette = Palette::for_theme(dark);
            assert!(palette.grid_minor.a() < palette.grid_major.a());
            assert!(palette.grid_major.a() <= 64, "grid must stay faint");
        }
    }

    #[test]
    fn insertion_snaps_to_grid_and_stays_on_page() {
        let mut worksheet = mathcrab_document::Worksheet::new("grid");
        worksheet.pages = vec![mathcrab_document::Page {
            width: 612.0,
            height: 792.0,
        }];
        let snapped = snap_to_grid(
            &worksheet,
            0,
            mathcrab_document::Position { x: 101.0, y: 47.0 },
        );
        assert!((snapped.x - 100.8).abs() < 1e-3);
        assert!((snapped.y - 43.2).abs() < 1e-3);
        let edge = snap_to_grid(
            &worksheet,
            0,
            mathcrab_document::Position { x: 700.0, y: -30.0 },
        );
        assert!(edge.x + INSERTION_BOX.width <= 612.0);
        assert_eq!(edge.y, 0.0);
    }

    #[test]
    fn palette_has_contrast_between_ink_and_page() {
        for dark in [false, true] {
            let palette = Palette::for_theme(dark);
            assert_ne!(palette.ink, palette.page);
            assert_ne!(palette.result, palette.page);
        }
    }

    fn relative_luminance(color: Color32) -> f32 {
        fn channel(value: u8) -> f32 {
            let value = f32::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        }
        let [red, green, blue, _] = color.to_array();
        0.2126 * channel(red) + 0.7152 * channel(green) + 0.0722 * channel(blue)
    }

    fn contrast_ratio(a: Color32, b: Color32) -> f32 {
        let first = relative_luminance(a);
        let second = relative_luminance(b);
        let (lighter, darker) = if first >= second {
            (first, second)
        } else {
            (second, first)
        };
        (lighter + 0.05) / (darker + 0.05)
    }

    #[test]
    fn palette_contrast_meets_readable_thresholds() {
        for (dark, status_bg) in [
            (false, Color32::from_rgb(248, 248, 248)),
            (true, Color32::from_rgb(27, 27, 27)),
        ] {
            let palette = Palette::for_theme(dark);
            assert!(
                contrast_ratio(palette.ink, palette.page) >= 7.0,
                "page text contrast"
            );
            assert!(
                contrast_ratio(palette.status_error, status_bg) >= 4.5,
                "error status contrast"
            );
            assert!(
                contrast_ratio(palette.status_success, status_bg) >= 4.5,
                "success status contrast"
            );
            assert!(
                contrast_ratio(palette.focus, palette.canvas_bg) >= 3.0,
                "focus ring contrast"
            );
        }
    }

    #[test]
    fn page_setup_updates_blank_without_marking_dirty_and_leaves_loaded_pages() {
        let setup = crate::page_setup::PageSetup {
            size: crate::page_setup::PageSize::A4,
            orientation: crate::page_setup::PageOrientation::Landscape,
            ..crate::page_setup::PageSetup::default()
        };
        let mut app = MathcrabApp::with_paths(StartupOptions::default(), None, None);
        assert!(app.update_page_setup(setup, false));
        assert!(!app.document().dirty);
        assert_eq!(app.document().worksheet.pages[0], setup.page());

        let path = temp_path("loaded-page-setup");
        fs::write(&path, to_mcrab_string(&synthetic_worksheet()).unwrap()).unwrap();
        let mut loaded =
            MathcrabApp::with_preferences_path(StartupOptions { open: Some(path) }, None);
        let before = loaded.document().worksheet.pages.clone();
        assert!(!loaded.update_page_setup(setup, false));
        assert_eq!(loaded.document().worksheet.pages, before);
        assert!(!loaded.document().dirty);
        assert!(loaded.update_page_setup(setup, true));
        assert_eq!(loaded.document().worksheet.pages, vec![setup.page()]);
        assert!(loaded.undo());
        assert_eq!(loaded.document().worksheet.pages, before);
    }

    #[test]
    fn add_page_current_copies_existing_document_page_geometry_over_preferences() {
        let mut app = MathcrabApp::with_paths(StartupOptions::default(), None, None);
        let a4 = mathcrab_document::Page {
            width: 595.276,
            height: 841.89,
        };
        app.document.worksheet.pages = vec![a4];
        assert_eq!(app.add_page_current(), Some(1));
        assert_eq!(app.document.worksheet.pages, vec![a4, a4]);
    }

    #[test]
    fn editing_through_session_updates_sheet_without_mutating_worksheet() {
        let path = temp_path("edit-session");
        fs::write(&path, to_mcrab_string(&synthetic_worksheet()).unwrap()).unwrap();
        let mut app = MathcrabApp::with_preferences_path(
            StartupOptions {
                open: Some(path.clone()),
            },
            None,
        );
        app.model.selected_region = Some(1);
        assert!(app.start_editing_selected());
        app.sync_sheet_if_needed();
        assert_eq!(app.editing_region(), Some(1));
        assert!(app.editor_mut().select_all());
        assert!(app.editor_mut().insert_text("F/4 ="));
        app.sync_sheet_if_needed();
        let RegionDisplayKind::Math { outcome, .. } = &app.sheet().regions[1].kind else {
            panic!("expected math region");
        };
        assert_eq!(outcome, &Some(EvalOutcome::Value("1".into())));
        assert!(app.document().dirty);
        // Invalid input keeps stale result and inline diagnostic.
        assert!(app.editor_mut().select_all());
        assert!(app.editor_mut().insert_text("1 +"));
        app.sync_sheet_if_needed();
        let RegionDisplayKind::Math {
            parse_error,
            outcome,
            ..
        } = &app.sheet().regions[1].kind
        else {
            panic!("expected math region");
        };
        assert!(parse_error.is_some());
        assert!(outcome.as_ref().is_some_and(EvalOutcome::is_stale));
        assert!(
            app.sheet().regions[1]
                .accessible_label()
                .contains("parse error")
        );
        let _ = fs::remove_file(path);
    }

    #[test]
    fn local_program_variables_stay_variables_and_program_bars_are_doubled() {
        let source = "f(n) := { s ← 0; for i in 1..n { s ← s + i^2 }; s }";
        let statement = mathcrab_parser::parse_statement(source).unwrap();
        let mut ws = Worksheet::new("program style");
        let id = ws.add(
            Position { x: 72.0, y: 72.0 },
            RegionKind::Math(statement.clone()),
        );
        let app = MathcrabApp::with_paths(StartupOptions::default(), None, None);
        let mut app = app;
        app.document.worksheet = ws;
        app.editor.reset_for_worksheet(&app.document.worksheet);
        app.refresh_sheet();
        let defined = app.defined_names_up_to(id);
        assert!(defined.contains("s"), "{defined:?}");
        assert!(defined.contains("i"), "{defined:?}");
        assert!(!is_unit_symbol_in_scope("s", &defined));

        let layout_box = layout_statement_with_options(
            &statement,
            &LayoutStyle::new(MATH_FONT_SIZE),
            &mathcrab_render::DeterministicShaper::default(),
            LayoutOptions::default(),
        );
        let ops = layout_to_draw_ops(&layout_box, Point::default());
        let vertical: Vec<(f32, f32)> = ops
            .into_iter()
            .filter_map(|op| match op {
                DrawOp::Line { from, to, .. } if (to.x - from.x).abs() < 0.01 => {
                    Some((from.x, to.y - from.y))
                }
                _ => None,
            })
            .collect();
        assert!(
            vertical.len() >= 4,
            "expected double outer and nested bars, got {vertical:?}"
        );
        let max_height = vertical
            .iter()
            .map(|(_, height)| *height)
            .fold(0.0_f32, f32::max);
        let outer_bars = vertical
            .iter()
            .filter(|(_, height)| *height >= max_height * 0.9)
            .count();
        assert!(
            outer_bars >= 2,
            "program block should render double outer bars: {vertical:?}"
        );
        assert!(
            vertical
                .iter()
                .any(|(_, height)| *height < max_height * 0.9),
            "loop body should render nested bars: {vertical:?}"
        );
    }

    #[test]
    fn inline_math_mode_changes_do_not_pollute_undo_history() {
        let mut app = MathcrabApp::with_paths(StartupOptions::default(), None, None);
        let rich_id = app
            .create_region(RegionTool::RichText, 0, Position { x: 72.0, y: 72.0 })
            .expect("rich text region");
        assert_eq!(app.editor.active_region(), Some(rich_id));
        assert!(app.insert_rich_embedded_math());
        assert!(app.apply_embedded_math_edit_text("1+"));
        let embedded_id = app
            .editor
            .active_rich_text_editor()
            .and_then(|editor| editor.active_embedded_math_id())
            .expect("embedded math active");

        // Ignore the content-authoring transactions; only mode changes and
        // word selection must be state-only.
        app.history.clear();
        assert!(app.commit_active_embedded_edit());
        assert!(!app.can_undo(), "committing inline math must not add undo");
        let editor = app.editor.active_rich_text_editor_mut().unwrap();
        assert!(editor.enter_embedded_math_edit_from_statement(embedded_id, false));
        assert!(editor.select_word_at(RichTextPosition::new(0, 1)));
        assert!(!app.can_undo(), "selection must not add undo");
        app.sync_sheet_if_needed();
        let RegionDisplayKind::RichText { outcomes, .. } = &app
            .sheet()
            .regions
            .iter()
            .find(|region| region.id == rich_id)
            .unwrap()
            .kind
        else {
            panic!("rich text display");
        };
        assert!(
            outcomes
                .get(&embedded_id)
                .is_none_or(|outcome| outcome.is_none())
        );
        // Esc-style commit through finish_editing stays transaction-free.
        app.finish_editing();
        assert!(!app.can_undo(), "leaving inline math must not add undo");
    }

    #[test]
    fn struct_editor_undo_does_not_pollute_document_history() {
        let path = temp_path("struct-undo-history");
        fs::write(&path, to_mcrab_string(&synthetic_worksheet()).unwrap()).unwrap();
        let mut app = MathcrabApp::with_preferences_path(
            StartupOptions {
                open: Some(path.clone()),
            },
            None,
        );
        app.model.selected_region = Some(1);
        assert!(app.start_editing_selected());
        app.sync_sheet_if_needed();
        let initial_source = app.editor.active_source().unwrap().to_string();

        // Perform a structural edit (`+` then `9`), which pushes forward history.
        assert_eq!(
            app.apply_math_action(MathEditAction::InsertChar('+')),
            MathEditOutcome::Changed
        );
        assert_eq!(
            app.apply_math_action(MathEditAction::InsertChar('9')),
            MathEditOutcome::Changed
        );
        app.flush_editor_journal();
        let edited_source = app.editor.active_source().unwrap().to_string();
        assert_ne!(edited_source, initial_source);

        let history_len_before_undo = app.history.undo_len();

        // Undo through StructEditor until its local undo stack empties.
        while app
            .struct_editor
            .as_ref()
            .is_some_and(|(_, se)| se.can_undo())
        {
            assert_eq!(
                app.apply_math_action(MathEditAction::Undo),
                MathEditOutcome::Changed
            );
            app.flush_editor_journal();
        }
        assert_eq!(
            mathcrab_parser::parse_statement(app.editor.active_source().unwrap()).unwrap(),
            mathcrab_parser::parse_statement(&initial_source).unwrap()
        );
        // StructEditor::Undo must NOT have pushed synthetic forward entries into DocumentHistory.
        assert_eq!(app.history.undo_len(), history_len_before_undo);

        // One more undo falls through to DocumentHistory and must NOT re-apply `edited_source`.
        app.perform_undo();
        assert_ne!(app.editor.active_source(), Some(edited_source.as_str()));
        let _ = fs::remove_file(path);
    }
}
