//! Every keyboard shortcut, in one table.
//!
//! The key handlers look up what a key does here, the menus and hints look up
//! which keys to show, and the shortcuts window lists the table. A shortcut is
//! added or changed in one place.
//!
//! Entries that run [`Run::Built`] are keys the editors handle themselves, such
//! as the arrows; the table only describes them.

use std::sync::LazyLock;

use eframe::egui::{Key, Modifiers};

use super::RegionTool;
use crate::controls::DataImportKind;
use crate::editor::Template;
use crate::ribbon_model::RibbonAction;
use crate::rich_text_editor::TextFormatAction;
use crate::struct_editor::{InfixKind, MathEditAction, PostfixKind, ProgramStatementKind};
use mathcrab_core::{CompareOp, LogicalOp};

/// Where a shortcut works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    /// Everywhere, unless the math being edited uses the keys itself.
    Always,
    /// While nothing is being edited.
    Page,
    /// While nothing is being edited and no insertion mark is waiting for
    /// content.
    Blocks,
    /// While editing math, and at the insertion mark, where it starts a math
    /// block.
    Math,
    /// While editing a program.
    Program,
    /// While editing text.
    Text,
}

/// Name of the key that removes blocks and, at the insertion mark, lines.
const DELETE: &str = "Delete block or empty line below";

/// What a shortcut does.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Run {
    /// Command that is also in the Ribbon or a menu.
    Command(RibbonAction),
    /// Insert a block at the insertion mark.
    Insert(RegionTool),
    /// Change the math being edited.
    Math(MathEditAction),
    /// Type a symbol into the math being edited.
    Symbol(&'static str),
    /// Wrap the math being edited.
    Template(Template),
    /// Format the selected text.
    Format(TextFormatAction),
    Hyperlink,
    InlineMath,
    NewTab,
    CloseTab,
    NextTab,
    PreviousTab,
    /// Handled by what is being edited.
    Built,
}

/// One shortcut.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shortcut {
    pub(super) scope: Scope,
    /// The keys as they are shown, such as `Ctrl+Shift+T`.
    pub(super) keys: &'static str,
    pub(super) name: &'static str,
    pub(super) run: Run,
}

/// Titled group of shortcuts, in the order of the shortcuts window.
pub(super) struct Group {
    pub(super) title: &'static str,
    pub(super) shortcuts: Vec<Shortcut>,
}

/// A key press, independent of whether Shift turned the key into a symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Press {
    ctrl: bool,
    shift: bool,
    alt: bool,
    key: Key,
}

impl Press {
    pub(super) fn new(key: Key, modifiers: Modifiers) -> Self {
        Self {
            ctrl: modifiers.command || modifiers.ctrl,
            shift: modifiers.shift,
            alt: modifiers.alt,
            key: unshifted(key),
        }
    }

    /// Read keys as the table writes them. `None` for descriptions such as
    /// `Arrows`, which stand for several keys.
    fn parse(keys: &str) -> Option<Self> {
        let mut rest = keys;
        let mut part = |name: &str| match rest.strip_prefix(name) {
            Some(after) => {
                rest = after;
                true
            }
            None => false,
        };
        let (ctrl, shift, alt) = (part("Ctrl+"), part("Shift+"), part("Alt+"));
        let key = match rest {
            "Del" => Key::Delete,
            "Esc" => Key::Escape,
            "'" => Key::Quote,
            "~" => Key::Backtick,
            name => Key::from_name(name)?,
        };
        Some(Self {
            ctrl,
            shift,
            alt,
            key: unshifted(key),
        })
    }
}

/// The key that types a symbol without Shift. Keyboards report either one.
fn unshifted(key: Key) -> Key {
    match key {
        Key::Colon => Key::Semicolon,
        Key::OpenCurlyBracket => Key::OpenBracket,
        Key::CloseCurlyBracket => Key::CloseBracket,
        Key::Exclamationmark => Key::Num1,
        key => key,
    }
}

type Row = (Scope, &'static str, &'static str, Run);

static GROUPS: LazyLock<Vec<Group>> = LazyLock::new(|| {
    use ProgramStatementKind as Program;
    use RibbonAction as Do;
    use Scope::{Always, Blocks, Math, Page, Text};
    let edit = Run::Math;
    let statement = |kind| Run::Math(MathEditAction::InsertProgramStatement(kind));
    let postfix = |kind| Run::Math(MathEditAction::InsertPostfix(kind));
    let infix = |kind| Run::Math(MathEditAction::InsertInfix(kind));
    let compare = |op| Run::Math(MathEditAction::InsertCompare(op));
    let run = Run::Command;
    let groups: Vec<(&'static str, Vec<Row>)> = vec![
        (
            "Files",
            vec![
                (Always, "Ctrl+N", "New worksheet", run(Do::New)),
                (Always, "Ctrl+Shift+N", "New tab", Run::NewTab),
                (Always, "Ctrl+O", "Open", run(Do::Open)),
                (Always, "Ctrl+S", "Save", run(Do::Save)),
                (Always, "Ctrl+Shift+S", "Save as", run(Do::SaveAs)),
                (Always, "Ctrl+Alt+E", "Export PDF", run(Do::ExportPdfAll)),
                (Always, "Ctrl+W", "Close tab", Run::CloseTab),
                (Always, "Ctrl+Tab", "Next tab", Run::NextTab),
                (Always, "Ctrl+Shift+Tab", "Previous tab", Run::PreviousTab),
            ],
        ),
        (
            "Worksheet",
            vec![
                (
                    Always,
                    "F7",
                    "Next spelling mistake",
                    run(Do::NextMisspelling),
                ),
                (Always, "F5", "Calculate", run(Do::RecalculateNow)),
                (Always, "F9", "Calculate", run(Do::RecalculateNow)),
                (
                    Always,
                    "Ctrl+F5",
                    "Calculate everything again",
                    run(Do::RecalculateAll),
                ),
                (
                    Always,
                    "F2",
                    "Function list",
                    run(Do::ToggleFunctionsBrowser),
                ),
                (
                    Always,
                    "F1",
                    "Keyboard shortcuts",
                    run(Do::OpenShortcutsHelp),
                ),
                (Always, "Ctrl+P", "Print", run(Do::PrintPdf)),
                (Blocks, "Ctrl+Shift+P", "Page setup", run(Do::OpenPageSetup)),
                (
                    Page,
                    "Ctrl+,",
                    "Display settings",
                    run(Do::OpenDisplaySettings),
                ),
                (Page, "PageUp", "Previous page", run(Do::PrevPage)),
                (Page, "PageDown", "Next page", run(Do::NextPage)),
                (Page, "Ctrl++", "Zoom in", Run::Built),
                (Page, "Ctrl+-", "Zoom out", Run::Built),
                (Page, "Ctrl+0", "Zoom to 100%", Run::Built),
            ],
        ),
        (
            "Insert",
            vec![
                (Page, "Ctrl+Shift+M", "Math", Run::Insert(RegionTool::Math)),
                (
                    Page,
                    "Ctrl+T",
                    "Text box",
                    Run::Insert(RegionTool::RichText),
                ),
                (Page, "Ctrl+Shift+T", "Text block", run(Do::InsertTextBlock)),
                (Page, "Ctrl+2", "XY plot", run(Do::InsertXyPlot)),
                (Page, "Ctrl+3", "3D plot", run(Do::InsertPlot3DPlot)),
                (Page, "Ctrl+4", "Polar plot", run(Do::InsertPolarPlot)),
                (Page, "Ctrl+5", "Contour plot", run(Do::InsertContourPlot)),
                (Page, "Ctrl+6", "Table", run(Do::InsertInputTable)),
                (Page, "Ctrl+7", "Solve block", run(Do::InsertSolveBlock)),
                (Page, "Ctrl+Shift+A", "Area", run(Do::InsertCollapsibleArea)),
                (Page, "Ctrl+Enter", "New page", run(Do::AddPage)),
                (
                    Page,
                    "Ctrl+Shift+E",
                    "Excel data",
                    run(Do::InsertDataImport(DataImportKind::Excel)),
                ),
                (
                    Page,
                    "Ctrl+Shift+W",
                    "Worksheet",
                    run(Do::InsertIncludeWorksheet),
                ),
            ],
        ),
        (
            "Edit",
            vec![
                (Always, "Ctrl+Z", "Undo", Run::Built),
                (Always, "Ctrl+Y", "Redo", Run::Built),
                (Always, "Ctrl+X", "Cut", Run::Built),
                (Always, "Ctrl+C", "Copy", Run::Built),
                (Always, "Ctrl+V", "Paste", Run::Built),
                (Always, "Ctrl+A", "Select all", Run::Built),
                (Always, "Ctrl+F", "Find", run(Do::OpenFind)),
                (Always, "Ctrl+H", "Replace", run(Do::OpenReplace)),
                (
                    Blocks,
                    "Ctrl+D",
                    "Duplicate block",
                    run(Do::DuplicateRegion),
                ),
                (Page, "Del", DELETE, Run::Built),
                (Page, "Arrows", "Move the mark or block", Run::Built),
                (Page, "Shift+Arrows", "Resize block", Run::Built),
                (Page, "Enter", "Edit block or insert a line", Run::Built),
                (
                    Page,
                    "Backspace",
                    "Remove an empty block or the empty line above",
                    Run::Built,
                ),
                (Always, "Esc", "Stop editing or deselect", Run::Built),
                (Page, "Shift+F10", "Right-click menu", Run::Built),
            ],
        ),
        (
            "Write math",
            vec![
                (Math, ":", "Define :=", Run::Built),
                (Math, "=", "Calculate result", Run::Built),
                (
                    Math,
                    "Ctrl+.",
                    "Symbolic result →",
                    edit(MathEditAction::InsertSymbolicEval),
                ),
                (
                    Math,
                    "Ctrl+Shift+~",
                    "Define everywhere ≡",
                    edit(MathEditAction::InsertGlobalDefine),
                ),
                (Math, "\"", "Start a text box", Run::Built),
                (Math, "/", "Fraction", Run::Built),
                (Math, "^", "Power", Run::Built),
                (Math, "\\", "Square root", Run::Built),
                (
                    Math,
                    "Ctrl+\\",
                    "Root of any order",
                    edit(MathEditAction::NthRoot),
                ),
                (Math, "|", "Absolute value", Run::Built),
                (Math, "[", "Index of a vector or matrix", Run::Built),
                (
                    Math,
                    "Ctrl+-",
                    "Subscript in a name",
                    edit(MathEditAction::ToggleSubscript),
                ),
                (
                    Math,
                    "Ctrl+G",
                    "Greek letter",
                    edit(MathEditAction::ToggleGreek),
                ),
                (Math, "Ctrl+Shift+P", "π", Run::Symbol("π")),
                (Math, "Ctrl+Shift+Z", "∞", Run::Symbol("∞")),
                (
                    Math,
                    "Ctrl+Shift+Enter",
                    "Break a long line",
                    edit(MathEditAction::ToggleEquationBreak),
                ),
                (Math, "Space", "Select more", Run::Built),
                (Math, "Shift+Space", "Select less", Run::Built),
                (Math, "Tab", "Next empty place", Run::Built),
                (Math, "Enter", "Finish and go to the next row", Run::Built),
                (
                    Math,
                    "Alt+1",
                    "Put in a fraction",
                    Run::Template(Template::Fraction),
                ),
                (
                    Math,
                    "Alt+2",
                    "Raise to a power",
                    Run::Template(Template::Power),
                ),
                (
                    Math,
                    "Alt+3",
                    "Put under a root",
                    Run::Template(Template::Sqrt),
                ),
                (
                    Math,
                    "Alt+4",
                    "Put in parentheses",
                    Run::Template(Template::Parentheses),
                ),
            ],
        ),
        (
            "Operators",
            vec![
                (
                    Math,
                    "Ctrl+Shift+D",
                    "Derivative",
                    edit(MathEditAction::InsertDerivative { partial: false }),
                ),
                (
                    Math,
                    "Ctrl+D",
                    "Partial derivative",
                    edit(MathEditAction::InsertDerivative { partial: true }),
                ),
                (
                    Math,
                    "Ctrl+'",
                    "Prime f′",
                    edit(MathEditAction::InsertPrime),
                ),
                (
                    Math,
                    "Ctrl+Shift+G",
                    "Gradient",
                    edit(MathEditAction::InsertGradient),
                ),
                (
                    Math,
                    "Ctrl+Shift+I",
                    "Integral",
                    edit(MathEditAction::InsertIntegral),
                ),
                (Math, "Ctrl+L", "Limit", edit(MathEditAction::InsertLimit)),
                (
                    Math,
                    "Ctrl+Shift+4",
                    "Sum",
                    edit(MathEditAction::InsertSummation),
                ),
                (
                    Math,
                    "Ctrl+Shift+S",
                    "Sum",
                    edit(MathEditAction::InsertSummation),
                ),
                (
                    Math,
                    "Ctrl+Shift+3",
                    "Product",
                    edit(MathEditAction::InsertProduct),
                ),
                (
                    Math,
                    "Ctrl+M",
                    "Matrix",
                    edit(MathEditAction::InsertMatrix { rows: 1, cols: 1 }),
                ),
                (
                    Math,
                    "Shift+Enter",
                    "Matrix row / program line / symbolic keyword below",
                    Run::Built,
                ),
                (
                    Math,
                    "Shift+Space",
                    "Matrix column to the right",
                    Run::Built,
                ),
                (Math, "Shift+Backspace", "Delete matrix column", Run::Built),
                (
                    Math,
                    "Ctrl+Shift+T",
                    "Transpose",
                    postfix(PostfixKind::Transpose),
                ),
                (
                    Math,
                    "Ctrl+Shift+6",
                    "Vectorize",
                    postfix(PostfixKind::Vectorize),
                ),
                (
                    Math,
                    "Ctrl+Shift+C",
                    "Matrix column",
                    infix(InfixKind::MatrixColumn),
                ),
                (
                    Math,
                    "Ctrl+Shift+R",
                    "Matrix row",
                    infix(InfixKind::MatrixRow),
                ),
                (Math, "Ctrl+8", "Cross product", infix(InfixKind::Cross)),
                (
                    Math,
                    "Ctrl+Shift+9",
                    "Complex conjugate",
                    postfix(PostfixKind::Conjugate),
                ),
                (
                    Math,
                    "Ctrl+=",
                    "Equal to",
                    edit(MathEditAction::InsertBoldEqual),
                ),
                (
                    Math,
                    "Ctrl+9",
                    "Less than or equal ≤",
                    compare(CompareOp::Le),
                ),
                (
                    Math,
                    "Ctrl+0",
                    "Greater than or equal ≥",
                    compare(CompareOp::Ge),
                ),
                (
                    Math,
                    "Ctrl+Shift+7",
                    "And ∧",
                    edit(MathEditAction::InsertLogical(LogicalOp::And)),
                ),
                (
                    Math,
                    "Ctrl+Shift+2",
                    "Or ∨",
                    edit(MathEditAction::InsertLogical(LogicalOp::Or)),
                ),
                (
                    Math,
                    "Ctrl+Shift+1",
                    "Not ¬",
                    edit(MathEditAction::InsertNot),
                ),
                (
                    Math,
                    "Ctrl+Shift+5",
                    "Exclusive or ⊕",
                    infix(InfixKind::Xor),
                ),
            ],
        ),
        (
            "Programs",
            vec![
                (Math, "]", "Program line", Run::Built),
                (Math, "{", "Local assignment ←", Run::Built),
                (Math, "}", "if", Run::Built),
                (Math, "Ctrl+;", "else if", statement(Program::ElseIf)),
                (Math, "Ctrl+Shift+0", "also if", statement(Program::AlsoIf)),
                (Math, "Ctrl+Shift+]", "else", statement(Program::Else)),
                (Math, "Ctrl+Shift+'", "for", statement(Program::For)),
                (Math, "Ctrl+]", "while", statement(Program::While)),
                (
                    Scope::Program,
                    "Ctrl+\\",
                    "return",
                    statement(Program::Return),
                ),
                (Math, "Ctrl+Shift+[", "break", statement(Program::Break)),
                (
                    Math,
                    "Ctrl+Shift+;",
                    "continue",
                    statement(Program::Continue),
                ),
                (Math, "Ctrl+[", "try / on error", statement(Program::Try)),
                (
                    Math,
                    "Ctrl+J",
                    "Convert keyword to program operator",
                    edit(MathEditAction::ConvertToOperator),
                ),
            ],
        ),
        (
            "Text",
            vec![
                (
                    Text,
                    "Ctrl+B",
                    "Bold",
                    Run::Format(TextFormatAction::ToggleBold),
                ),
                (
                    Text,
                    "Ctrl+I",
                    "Italic",
                    Run::Format(TextFormatAction::ToggleItalic),
                ),
                (
                    Text,
                    "Ctrl+U",
                    "Underline",
                    Run::Format(TextFormatAction::ToggleUnderline),
                ),
                (
                    Text,
                    "Ctrl+-",
                    "Subscript",
                    Run::Format(TextFormatAction::ToggleSubscript),
                ),
                (Text, "Ctrl+K", "Link", Run::Hyperlink),
                (Text, "Ctrl+Shift+M", "Math inside text", Run::InlineMath),
            ],
        ),
    ];
    (groups.into_iter())
        .map(|(title, rows)| Group {
            title,
            shortcuts: (rows.into_iter())
                .map(|(scope, keys, name, run)| Shortcut {
                    scope,
                    keys,
                    name,
                    run,
                })
                .collect(),
        })
        .collect()
});

/// Shortcuts the key handlers look up, with their keys.
static PRESSES: LazyLock<Vec<(Press, &'static Shortcut)>> = LazyLock::new(|| {
    all()
        .filter(|shortcut| shortcut.run != Run::Built)
        .filter_map(|shortcut| Some((Press::parse(shortcut.keys)?, shortcut)))
        .collect()
});

/// All groups in the order of the shortcuts window.
pub(super) fn groups() -> &'static [Group] {
    &GROUPS
}

fn all() -> impl Iterator<Item = &'static Shortcut> {
    GROUPS.iter().flat_map(|group| &group.shortcuts)
}

/// What `press` does in `scope`.
pub(super) fn find(scope: Scope, press: Press) -> Option<&'static Run> {
    (PRESSES.iter())
        .find(|(keys, shortcut)| *keys == press && shortcut.scope == scope)
        .map(|(_, shortcut)| &shortcut.run)
}

/// The keys that run `action`, or an empty text.
pub(super) fn keys_for(action: &RibbonAction) -> &'static str {
    match action {
        RibbonAction::InsertMath => keys_of(&Run::Insert(RegionTool::Math)),
        RibbonAction::InsertTextBox => keys_of(&Run::Insert(RegionTool::RichText)),
        RibbonAction::EditMath(edit) => keys_of(&Run::Math(*edit)),
        RibbonAction::InsertSymbolicEval => keys_of(&Run::Math(MathEditAction::InsertSymbolicEval)),
        RibbonAction::InsertConstant(symbol) => keys_of(&Run::Symbol(symbol)),
        RibbonAction::EditLink => keys_of(&Run::Hyperlink),
        RibbonAction::InsertProgram => named("Program line"),
        RibbonAction::InsertProgramStatement(kind) => match kind {
            ProgramStatementKind::LocalAssign => named("Local assignment ←"),
            ProgramStatementKind::If => named("if"),
            kind => keys_of(&Run::Math(MathEditAction::InsertProgramStatement(*kind))),
        },
        RibbonAction::Undo => named("Undo"),
        RibbonAction::Redo => named("Redo"),
        RibbonAction::Cut => named("Cut"),
        RibbonAction::Copy => named("Copy"),
        RibbonAction::Paste => named("Paste"),
        RibbonAction::SelectAll => named("Select all"),
        RibbonAction::DeleteRegion | RibbonAction::RemoveLine => named(DELETE),
        RibbonAction::ZoomIn => named("Zoom in"),
        RibbonAction::ZoomOut => named("Zoom out"),
        RibbonAction::ZoomReset => named("Zoom to 100%"),
        action => keys_of(&Run::Command(*action)),
    }
}

/// The keys of the first shortcut that does `run`, or an empty text.
pub(super) fn keys_of(run: &Run) -> &'static str {
    all()
        .find(|shortcut| shortcut.run == *run)
        .map_or("", |shortcut| shortcut.keys)
}

fn named(name: &str) -> &'static str {
    all()
        .find(|shortcut| shortcut.name == name)
        .map_or("", |shortcut| shortcut.keys)
}

/// `hint` followed by the keys in parentheses, if there are any.
pub(super) fn with_keys(hint: &str, keys: &str) -> String {
    if keys.is_empty() {
        hint.to_owned()
    } else {
        format!("{hint} ({keys})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context_menu::{ContextInfo, ContextTarget, context_entries};
    use crate::math_palette::{CALCULUS_TILES, MATRIX_TILES, OPERATOR_TILES};

    #[test]
    fn every_command_has_readable_keys_and_none_is_taken_twice() {
        for shortcut in all().filter(|shortcut| shortcut.run != Run::Built) {
            assert!(Press::parse(shortcut.keys).is_some(), "{}", shortcut.keys);
        }
        for (index, (press, shortcut)) in PRESSES.iter().enumerate() {
            for (other_press, other) in &PRESSES[index + 1..] {
                assert!(
                    press != other_press || shortcut.scope != other.scope,
                    "{} is {} and {}",
                    shortcut.keys,
                    shortcut.name,
                    other.name
                );
            }
        }
    }

    #[test]
    fn menus_show_the_keys_of_the_table() {
        let tiles = [OPERATOR_TILES, CALCULUS_TILES, MATRIX_TILES];
        for tile in tiles.into_iter().flatten().flat_map(|part| part.tiles) {
            // Single characters are typed, not pressed as a shortcut.
            let typed = !tile.shortcut.contains('+') || tile.shortcut.len() == 1;
            if !typed || !keys_of(&Run::Math(tile.action)).is_empty() {
                let keys = keys_of(&Run::Math(tile.action));
                assert_eq!(tile.shortcut, keys, "{}", tile.name);
            }
        }
        for target in [
            ContextTarget::Page,
            ContextTarget::Blocks,
            ContextTarget::Content,
        ] {
            let info = ContextInfo {
                target,
                selected: 1,
                calculates: true,
                disabled: false,
                show_border: false,
                area: None,
                symbolic: None,
                control: Some(false),
                include: Some(false),
                plot: true,
                tagged: Some(false),
                misspelled: false,
                link: true,
                linkable: true,
                in_matrix: true,
                grid: true,
                empty_line: true,
            };
            for entry in context_entries(&info).into_iter().flatten() {
                // A click is not a key, so it is not in the table.
                if entry.shortcut != "Ctrl+Click" {
                    assert_eq!(entry.shortcut, keys_for(&entry.action), "{}", entry.label);
                }
            }
        }
    }

    #[test]
    fn symbols_on_shifted_keys_are_the_same_press() {
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let find = |key| find(Scope::Math, Press::new(key, shift));
        assert!(find(Key::Colon).is_some());
        assert_eq!(find(Key::Colon), find(Key::Semicolon));
        assert_eq!(find(Key::CloseCurlyBracket), find(Key::CloseBracket));
    }
}
