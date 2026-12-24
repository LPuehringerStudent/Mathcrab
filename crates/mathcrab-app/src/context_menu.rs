//! Contents of the right-click menus of the worksheet, without any drawing.
//!
//! A menu only lists commands that apply to what was clicked.

use crate::icons::Icon;
use crate::ribbon_model::RibbonAction;

/// What a right-click menu was opened on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextTarget {
    /// Empty page space, or the empty body of an area.
    Page,
    /// One or more selected blocks.
    Blocks,
    /// The content of the block being edited.
    Content,
}

/// State of a collapsible area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AreaState {
    /// Only the heading is shown.
    pub collapsed: bool,
    /// The content is protected.
    pub locked: bool,
    /// The outline is drawn.
    pub show_border: bool,
}

/// What a symbolic result hides while it is not being edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SymbolicState {
    /// The expression left of the arrow.
    pub hide_lhs: bool,
    /// The keywords above the arrow.
    pub hide_keywords: bool,
    /// There are keywords.
    pub has_keywords: bool,
}

/// Everything the menu contents depend on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextInfo {
    /// What was clicked.
    pub target: ContextTarget,
    /// Number of selected blocks.
    pub selected: usize,
    /// The block takes part in the calculation.
    pub calculates: bool,
    /// The block is left out of the calculation.
    pub disabled: bool,
    /// The block has an outline.
    pub show_border: bool,
    /// The clicked area, or the area whose empty body was clicked.
    pub area: Option<AreaState>,
    /// The block is a symbolic result.
    pub symbolic: Option<SymbolicState>,
    /// The block is an input control; whether its name is hidden.
    pub control: Option<bool>,
    /// The block is an included worksheet; whether it has a copy.
    pub include: Option<bool>,
    /// The block is a plot.
    pub plot: bool,
    /// Whether the block has a tag; `None` if it cannot have one.
    pub tagged: Option<bool>,
    /// The menu was opened on an unknown word.
    pub misspelled: bool,
    /// The menu was opened on a link.
    pub link: bool,
    /// Text that can hold links is being edited.
    pub linkable: bool,
    /// The math cursor is in a matrix.
    pub in_matrix: bool,
    /// The page grid is shown.
    pub grid: bool,
    /// Whether there is an empty line to remove below the insertion mark.
    pub empty_line: bool,
}

/// One row of a menu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContextEntry {
    /// Icon in front of the label.
    pub icon: Icon,
    /// What the command does.
    pub label: &'static str,
    /// Keyboard shortcut, or empty.
    pub shortcut: &'static str,
    /// Command to run.
    pub action: RibbonAction,
}

const fn entry(
    icon: Icon,
    label: &'static str,
    shortcut: &'static str,
    action: RibbonAction,
) -> ContextEntry {
    ContextEntry {
        icon,
        label,
        shortcut,
        action,
    }
}

/// Label `on` or `off` for a command that switches between two states.
const fn either(state: bool, on: &'static str, off: &'static str) -> &'static str {
    if state { on } else { off }
}

const CUT: ContextEntry = entry(Icon::Cut, "Cut", "Ctrl+X", RibbonAction::Cut);
const COPY: ContextEntry = entry(Icon::Copy, "Copy", "Ctrl+C", RibbonAction::Copy);
const PASTE: ContextEntry = entry(Icon::Paste, "Paste", "Ctrl+V", RibbonAction::Paste);

fn area_entries(area: AreaState) -> Vec<ContextEntry> {
    vec![
        entry(
            if area.collapsed {
                Icon::Expand
            } else {
                Icon::Collapse
            },
            either(area.collapsed, "Expand area", "Collapse area"),
            "",
            RibbonAction::ToggleAreaCollapse,
        ),
        entry(
            if area.locked {
                Icon::Unlock
            } else {
                Icon::Lock
            },
            either(area.locked, "Unlock area", "Lock area"),
            "",
            RibbonAction::ToggleAreaLock,
        ),
        entry(
            Icon::Border,
            either(area.show_border, "Hide border", "Show border"),
            "",
            RibbonAction::ToggleAreaBorder,
        ),
    ]
}

fn symbolic_entries(symbolic: SymbolicState) -> Vec<ContextEntry> {
    let mut entries = vec![entry(
        Icon::Symbolics,
        either(symbolic.hide_lhs, "Show left side", "Hide left side"),
        "",
        RibbonAction::ToggleHideSymbolicLhs,
    )];
    if symbolic.has_keywords {
        entries.push(entry(
            Icon::Label,
            either(symbolic.hide_keywords, "Show keywords", "Hide keywords"),
            "",
            RibbonAction::ToggleHideSymbolicKeywords,
        ));
    }
    entries
}

/// The menu for `info`: groups of commands, to be separated by lines.
pub fn context_entries(info: &ContextInfo) -> Vec<Vec<ContextEntry>> {
    let mut groups = match info.target {
        ContextTarget::Page => page_groups(info),
        ContextTarget::Blocks => block_groups(info),
        ContextTarget::Content => content_groups(info),
    };
    if info.misspelled {
        groups.insert(0, spelling_entries());
    }
    groups.retain(|group| !group.is_empty());
    groups
}

/// Commands for an unknown word, below its suggestions.
fn spelling_entries() -> Vec<ContextEntry> {
    let entry = |icon, label, action| entry(icon, label, "", action);
    vec![
        entry(
            Icon::Clear,
            "Ignore in this worksheet",
            RibbonAction::IgnoreMisspelling,
        ),
        entry(
            Icon::Plus,
            "Add to dictionary",
            RibbonAction::AddToDictionary,
        ),
    ]
}

fn include_entries(copied: bool) -> Vec<ContextEntry> {
    let keep = either(copied, "Stop using the copy", "Keep a copy");
    let entry = |icon, label, action| entry(icon, label, "", action);
    vec![
        entry(Icon::Include, "Open worksheet", RibbonAction::OpenInclude),
        entry(Icon::Reload, "Refresh", RibbonAction::RefreshInclude),
        entry(Icon::Copy, keep, RibbonAction::ToggleIncludeCopy),
    ]
}

fn tag_entry(tagged: Option<bool>) -> Option<ContextEntry> {
    let label = either(tagged?, "Edit tag…", "Add tag…");
    Some(entry(Icon::Label, label, "", RibbonAction::EditTag))
}

/// Commands for the clicked link, or for a new one in the text being edited.
fn link_entries(info: &ContextInfo) -> Vec<ContextEntry> {
    let mut entries = Vec::new();
    if info.link {
        entries.push(entry(
            Icon::Link,
            "Open link",
            "Ctrl+Click",
            RibbonAction::OpenLink,
        ));
        entries.push(entry(Icon::Copy, "Copy link", "", RibbonAction::CopyLink));
    }
    if info.linkable {
        let label = either(info.link, "Edit link…", "Link…");
        entries.push(entry(Icon::Link, label, "Ctrl+K", RibbonAction::EditLink));
    }
    if info.link && info.linkable {
        entries.push(entry(
            Icon::Clear,
            "Remove link",
            "",
            RibbonAction::RemoveLink,
        ));
    }
    entries
}

fn page_groups(info: &ContextInfo) -> Vec<Vec<ContextEntry>> {
    let insert = vec![
        entry(
            Icon::MathRegion,
            "Math",
            "Ctrl+Shift+M",
            RibbonAction::InsertMath,
        ),
        entry(
            Icon::TextBox,
            "Text box",
            "Ctrl+T",
            RibbonAction::InsertTextBox,
        ),
        entry(
            Icon::TextBlock,
            "Text block",
            "Ctrl+Shift+T",
            RibbonAction::InsertTextBlock,
        ),
        entry(Icon::Image, "Image…", "", RibbonAction::InsertImage),
        entry(
            Icon::Table,
            "Table",
            "Ctrl+6",
            RibbonAction::InsertInputTable,
        ),
        entry(
            Icon::PlotXy,
            "XY plot",
            "Ctrl+2",
            RibbonAction::InsertXyPlot,
        ),
        entry(
            Icon::SolveBlock,
            "Solve block",
            "Ctrl+7",
            RibbonAction::InsertSolveBlock,
        ),
    ];
    if let Some(area) = info.area {
        // Pages and areas do not go inside an area.
        return vec![vec![PASTE], insert, area_entries(area)];
    }
    let page = vec![
        entry(
            Icon::Area,
            "Area",
            "Ctrl+Shift+A",
            RibbonAction::InsertCollapsibleArea,
        ),
        entry(
            Icon::PageAdd,
            "New page",
            "Ctrl+Enter",
            RibbonAction::AddPage,
        ),
    ];
    let mut space = vec![entry(Icon::LineAdd, "Add line", "", RibbonAction::AddLine)];
    if info.empty_line {
        space.push(entry(
            Icon::LineRemove,
            "Remove line",
            "Del",
            RibbonAction::RemoveLine,
        ));
    }
    let grid = entry(
        Icon::Grid,
        either(info.grid, "Hide grid", "Show grid"),
        "",
        RibbonAction::ToggleShowGrid,
    );
    vec![vec![PASTE], insert, page, space, vec![grid]]
}

fn block_groups(info: &ContextInfo) -> Vec<Vec<ContextEntry>> {
    let edit = vec![
        CUT,
        COPY,
        entry(
            Icon::Duplicate,
            "Duplicate",
            "Ctrl+D",
            RibbonAction::DuplicateRegion,
        ),
        entry(Icon::Delete, "Delete", "Del", RibbonAction::DeleteRegion),
    ];
    if info.selected > 1 {
        use crate::region_arrange::{AlignmentEdge, SeparationAxis};
        return vec![
            edit,
            vec![
                entry(
                    Icon::AlignLeft,
                    "Align left",
                    "",
                    RibbonAction::AlignSelection(AlignmentEdge::Left),
                ),
                entry(
                    Icon::AlignTop,
                    "Align top",
                    "",
                    RibbonAction::AlignSelection(AlignmentEdge::Top),
                ),
                entry(
                    Icon::SeparateHorizontal,
                    "Spread across",
                    "",
                    RibbonAction::SeparateSelection(SeparationAxis::Horizontal),
                ),
                entry(
                    Icon::SeparateVertical,
                    "Spread down",
                    "",
                    RibbonAction::SeparateSelection(SeparationAxis::Vertical),
                ),
            ],
        ];
    }
    if let Some(area) = info.area {
        let mut commands = area_entries(area);
        commands.extend(tag_entry(info.tagged));
        return vec![edit, commands];
    }
    let control = info.control.map(|hidden| {
        vec![
            entry(
                Icon::Preferences,
                "Settings…",
                "",
                RibbonAction::EditControl,
            ),
            entry(
                Icon::Label,
                either(hidden, "Show left side", "Hide left side"),
                "",
                RibbonAction::ToggleControlName,
            ),
        ]
    });
    let plot = if info.plot {
        vec![entry(
            Icon::Titles,
            "Titles…",
            "",
            RibbonAction::PlotOpenTitles,
        )]
    } else {
        Vec::new()
    };
    let mut block = Vec::new();
    if info.calculates {
        block.push(entry(
            Icon::Disable,
            either(info.disabled, "Calculate this block", "Skip in calculation"),
            "",
            RibbonAction::ToggleDisableRegion,
        ));
    }
    block.push(entry(
        Icon::Border,
        either(info.show_border, "Hide border", "Show border"),
        "",
        RibbonAction::ToggleShowBorder,
    ));
    block.extend(tag_entry(info.tagged));
    vec![
        edit,
        link_entries(info),
        info.include.map(include_entries).unwrap_or_default(),
        control.unwrap_or_default(),
        plot,
        info.symbolic.map(symbolic_entries).unwrap_or_default(),
        block,
    ]
}

fn content_groups(info: &ContextInfo) -> Vec<Vec<ContextEntry>> {
    let edit = vec![
        CUT,
        COPY,
        PASTE,
        entry(
            Icon::SelectAll,
            "Select all",
            "Ctrl+A",
            RibbonAction::SelectAll,
        ),
    ];
    let mut matrix = Vec::new();
    if info.in_matrix {
        matrix = [
            (
                Icon::RowAbove,
                "Insert row above",
                RibbonAction::MatrixInsertRowAbove,
            ),
            (
                Icon::RowBelow,
                "Insert row below",
                RibbonAction::MatrixInsertRowBelow,
            ),
            (
                Icon::ColumnLeft,
                "Insert column left",
                RibbonAction::MatrixInsertColLeft,
            ),
            (
                Icon::ColumnRight,
                "Insert column right",
                RibbonAction::MatrixInsertColRight,
            ),
            (Icon::RowDelete, "Delete row", RibbonAction::MatrixDeleteRow),
            (
                Icon::ColumnDelete,
                "Delete column",
                RibbonAction::MatrixDeleteCol,
            ),
        ]
        .map(|(icon, label, action)| entry(icon, label, "", action))
        .to_vec();
    }
    vec![
        edit,
        link_entries(info),
        matrix,
        info.symbolic.map(symbolic_entries).unwrap_or_default(),
    ]
}
