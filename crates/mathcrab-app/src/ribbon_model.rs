//! Pure, toolkit-free data model for the Mathcad-style Ribbon, operator
//! palette, Greek symbol palette, and engineering unit catalog.
//!
//! This module contains zero GUI-toolkit dependencies (`egui`/`eframe`) so all
//! ribbon state transitions, formatting option mappings, and catalog integrity
//! invariants can be tested headlessly.

use mathcrab_core::FormatOptions;
use mathcrab_document::{GridSize, PageViewMode};
use mathcrab_plot::{
    Color as PlotColor, ColorMap as PlotColorMap, LineStyle as PlotLineStyle,
    SymbolKind as PlotSymbolKind, TraceStyle as PlotTraceStyle,
};

use crate::calculation::UnitSystemSetting;
use crate::controls::DataImportKind;
use crate::error_tracing::ErrorNavigation;
use crate::formatting::{IdentifierLabel, ResultFormatEdit};
use crate::region_arrange::{AlignmentEdge, SeparationAxis};
use crate::struct_editor::{InfixKind, PostfixKind, ProgramStatementKind};

/// Minimum display precision (significant digits or fixed decimal places).
pub const MIN_PRECISION: usize = 1;

/// Maximum display precision (significant digits or fixed decimal places).
pub const MAX_PRECISION: usize = 15;

/// Default display precision, matching the worksheet document default.
pub const DEFAULT_PRECISION: usize = 4;

/// Top-level tabs displayed in the worksheet Ribbon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RibbonTab {
    /// Math authoring: regions, operators, calculus, programming, symbolic
    /// keywords, constants, labels, and units.
    #[default]
    Math,
    /// Matrices/Tables: visual `M × N` insert grid, row/column editing, and
    /// matrix/vector operators.
    MatricesTables,
    /// Math Formatting: per-region result formatting, matrix display options,
    /// and identifier label styling.
    Formatting,
    /// Rich text formatting: font, paragraph, lists, styles and links.
    TextFormatting,
    /// Document and page layout: pages, page setup, view modes, headers and
    /// footers, collapsible areas, images, tables, solve blocks and
    /// align/separate arrangement.
    Document,
    /// Calculation: Calculate Now, Auto Calculation, Disable Region, Stop All,
    /// worksheet settings (ORIGIN/TOL/CTOL/seed/unit system) and error tracing.
    Calculation,
    /// Plot authoring: insert plots, traces, styles, axes, markers and
    /// crosshair controls.
    Plots,
    /// Functions: searchable All Functions panel and categorized function
    /// dropdowns backed by the core function metadata registry.
    Functions,
    /// Input/Output: file access, Dataset Import helpers, Include Worksheet,
    /// and interactive input controls.
    InputOutput,
}

impl RibbonTab {
    /// All ribbon tabs in display order, matching Mathcad Prime 12's Ribbon.
    pub const ALL: &'static [Self] = &[
        Self::Math,
        Self::InputOutput,
        Self::Functions,
        Self::MatricesTables,
        Self::Plots,
        Self::Formatting,
        Self::TextFormatting,
        Self::Calculation,
        Self::Document,
    ];

    /// Human-readable tab title.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Math => "Math",
            Self::MatricesTables => "Matrices/Tables",
            Self::Formatting => "Math Formatting",
            Self::TextFormatting => "Text Formatting",
            Self::Document => "Document",
            Self::Calculation => "Calculation",
            Self::Plots => "Plots",
            Self::Functions => "Functions",
            Self::InputOutput => "Input/Output",
        }
    }

    /// Zero-based position of this tab in [`Self::ALL`].
    pub const fn index(self) -> usize {
        match self {
            Self::Math => 0,
            Self::InputOutput => 1,
            Self::Functions => 2,
            Self::MatricesTables => 3,
            Self::Plots => 4,
            Self::Formatting => 5,
            Self::TextFormatting => 6,
            Self::Calculation => 7,
            Self::Document => 8,
        }
    }
}

/// Interactive input-control tool offered by the Input/Output Ribbon tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputControlTool {
    /// Numeric slider control.
    Slider,
    /// Boolean/numeric checkbox control.
    CheckBox,
    /// Named-rows dropdown control.
    ComboBox,
    /// Numeric text-box control.
    TextBox,
    /// Mutually exclusive radio-button group.
    RadioButton,
}

impl InputControlTool {
    /// All input-control tools in Ribbon display order.
    pub const ALL: &'static [Self] = &[
        Self::Slider,
        Self::CheckBox,
        Self::ComboBox,
        Self::TextBox,
        Self::RadioButton,
    ];

    /// Ribbon button label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Slider => "Slider",
            Self::CheckBox => "CheckBox",
            Self::ComboBox => "ComboBox",
            Self::TextBox => "TextBox",
            Self::RadioButton => "RadioButton",
        }
    }
}

/// Named color swatch for font and highlight color pickers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorSwatch {
    /// Accessible color name.
    pub name: &'static str,
    /// HTML color in `#rrggbb` form.
    pub hex: &'static str,
}

/// Font sizes in points offered by the Text Formatting Ribbon tab.
pub const TEXT_FONT_SIZES: &[f32] = &[
    8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 28.0, 32.0, 36.0, 48.0, 72.0,
];

/// Standard font color palette (Mathcad-style theme colors).
pub const TEXT_COLOR_PALETTE: &[ColorSwatch] = &[
    ColorSwatch {
        name: "Automatic",
        hex: "#000000",
    },
    ColorSwatch {
        name: "Dark Red",
        hex: "#c00000",
    },
    ColorSwatch {
        name: "Red",
        hex: "#ff0000",
    },
    ColorSwatch {
        name: "Orange",
        hex: "#ed7d31",
    },
    ColorSwatch {
        name: "Gold",
        hex: "#ffc000",
    },
    ColorSwatch {
        name: "Green",
        hex: "#00b050",
    },
    ColorSwatch {
        name: "Teal",
        hex: "#008080",
    },
    ColorSwatch {
        name: "Blue",
        hex: "#0070c0",
    },
    ColorSwatch {
        name: "Dark Blue",
        hex: "#002060",
    },
    ColorSwatch {
        name: "Purple",
        hex: "#7030a0",
    },
    ColorSwatch {
        name: "Gray",
        hex: "#7f7f7f",
    },
    ColorSwatch {
        name: "Dark Gray",
        hex: "#404040",
    },
    ColorSwatch {
        name: "Black",
        hex: "#000000",
    },
    ColorSwatch {
        name: "White",
        hex: "#ffffff",
    },
];

/// Highlight color palette for the Text Formatting Ribbon tab.
pub const TEXT_HIGHLIGHT_PALETTE: &[ColorSwatch] = &[
    ColorSwatch {
        name: "No Highlight",
        hex: "#00000000",
    },
    ColorSwatch {
        name: "Yellow",
        hex: "#ffff00",
    },
    ColorSwatch {
        name: "Bright Green",
        hex: "#00ff00",
    },
    ColorSwatch {
        name: "Turquoise",
        hex: "#00ffff",
    },
    ColorSwatch {
        name: "Pink",
        hex: "#ff00ff",
    },
    ColorSwatch {
        name: "Light Blue",
        hex: "#80d8ff",
    },
    ColorSwatch {
        name: "Light Orange",
        hex: "#ffcc80",
    },
    ColorSwatch {
        name: "Light Gray",
        hex: "#d9d9d9",
    },
];

/// Matrix/vector operator shortcuts offered by the Matrices/Tables tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatrixOperatorKind {
    /// Matrix transpose `Mᵀ`.
    Transpose,
    /// Matrix determinant `|M|`.
    Determinant,
    /// Matrix inverse `M⁻¹`.
    Inverse,
    /// Vector cross product `u × v`.
    Cross,
    /// Element-wise vectorization `→v`.
    Vectorize,
    /// Matrix row selector `M^<r>`.
    MatrixRow,
    /// Matrix column selector `M^<c>`.
    MatrixColumn,
    /// Vector sum `∑v`.
    VectorSum,
}

/// Metadata for a matrix/vector operator button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MatrixOperatorItem {
    /// Operator variant.
    pub kind: MatrixOperatorKind,
    /// Button glyph.
    pub glyph: &'static str,
    /// Human-readable label.
    pub label: &'static str,
    /// Mathcad shortcut hint.
    pub shortcut: &'static str,
}

/// Matrix/vector operator gallery shown in the Matrices/Tables tab.
pub const MATRIX_OPERATORS: &[MatrixOperatorItem] = &[
    MatrixOperatorItem {
        kind: MatrixOperatorKind::Transpose,
        glyph: "Mᵀ",
        label: "Transpose",
        shortcut: "Ctrl+Shift+T",
    },
    MatrixOperatorItem {
        kind: MatrixOperatorKind::Determinant,
        glyph: "|M|",
        label: "Determinant",
        shortcut: "|M|",
    },
    MatrixOperatorItem {
        kind: MatrixOperatorKind::Inverse,
        glyph: "M⁻¹",
        label: "Inverse",
        shortcut: "M⁻¹",
    },
    MatrixOperatorItem {
        kind: MatrixOperatorKind::Cross,
        glyph: "u × v",
        label: "Cross Product",
        shortcut: "Ctrl+8",
    },
    MatrixOperatorItem {
        kind: MatrixOperatorKind::Vectorize,
        glyph: "→v",
        label: "Vectorize",
        shortcut: "Ctrl+Shift+6",
    },
    MatrixOperatorItem {
        kind: MatrixOperatorKind::MatrixRow,
        glyph: "M⟨r⟩",
        label: "Row",
        shortcut: "M^<r>",
    },
    MatrixOperatorItem {
        kind: MatrixOperatorKind::MatrixColumn,
        glyph: "M⟨c⟩",
        label: "Column",
        shortcut: "M^<c>",
    },
    MatrixOperatorItem {
        kind: MatrixOperatorKind::VectorSum,
        glyph: "∑v",
        label: "Vector Sum",
        shortcut: "∑v",
    },
];

/// Built-in math constant offered in the Constants ▾ menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConstantPaletteItem {
    /// Symbol inserted at the caret.
    pub symbol: &'static str,
    /// Human-readable name.
    pub label: &'static str,
}

/// Mathcad constants catalog shown in the Math tab.
pub const CONSTANTS_PALETTE: &[ConstantPaletteItem] = &[
    ConstantPaletteItem {
        symbol: "π",
        label: "Pi",
    },
    ConstantPaletteItem {
        symbol: "e",
        label: "Euler's number",
    },
    ConstantPaletteItem {
        symbol: "g",
        label: "Gravitational acceleration",
    },
    ConstantPaletteItem {
        symbol: "c",
        label: "Speed of light",
    },
    ConstantPaletteItem {
        symbol: "∞",
        label: "Infinity",
    },
    ConstantPaletteItem {
        symbol: "i",
        label: "Imaginary unit",
    },
    ConstantPaletteItem {
        symbol: "h",
        label: "Planck constant",
    },
    ConstantPaletteItem {
        symbol: "k",
        label: "Boltzmann constant",
    },
    ConstantPaletteItem {
        symbol: "N_A",
        label: "Avogadro constant",
    },
    ConstantPaletteItem {
        symbol: "ℏ",
        label: "Reduced Planck constant",
    },
    ConstantPaletteItem {
        symbol: "e_c",
        label: "Elementary charge",
    },
    ConstantPaletteItem {
        symbol: "m_u",
        label: "Atomic mass unit",
    },
    ConstantPaletteItem {
        symbol: "μ_0",
        label: "Vacuum permeability",
    },
    ConstantPaletteItem {
        symbol: "ε_0",
        label: "Vacuum permittivity",
    },
    ConstantPaletteItem {
        symbol: "σ",
        label: "Stefan–Boltzmann constant",
    },
    ConstantPaletteItem {
        symbol: "R_∞",
        label: "Rydberg constant",
    },
    ConstantPaletteItem {
        symbol: "Φ_0",
        label: "Magnetic flux quantum",
    },
    ConstantPaletteItem {
        symbol: "R",
        label: "Gas constant",
    },
];

/// Available trace line thicknesses in document points, matching Mathcad
/// Prime's `PlotLineTicknessType` menu (`0.5`, `1`, `2`, `4`, `6`).
pub const PLOT_THICKNESSES: &[f32] = &[0.5, 1.0, 2.0, 4.0, 6.0];

/// Named trace colors matching Mathcad Prime's default plot color table.
pub const PLOT_COLORS: &[(&str, PlotColor)] = &[
    ("Dark Blue", PlotColor::rgb(0, 0, 139)),
    ("Black", PlotColor::rgb(0, 0, 0)),
    ("Red", PlotColor::rgb(255, 0, 0)),
    ("Yellow", PlotColor::rgb(255, 255, 0)),
    ("Orange", PlotColor::rgb(255, 165, 0)),
    ("Green", PlotColor::rgb(0, 128, 0)),
    ("Blue", PlotColor::rgb(0, 0, 255)),
];

/// Trace rendering styles offered by the Plots Ribbon tab.
pub const PLOT_TRACE_STYLES: &[(PlotTraceStyle, &str)] = &[
    (PlotTraceStyle::Lines, "Line"),
    (PlotTraceStyle::Bar, "Bar"),
    (PlotTraceStyle::Points, "Scatter"),
    (PlotTraceStyle::LinesAndPoints, "Line + Symbol"),
    (PlotTraceStyle::Stem, "Stem"),
    (PlotTraceStyle::Step, "Step"),
];

/// Line dash styles offered by the Plots Ribbon tab.
pub const PLOT_LINE_STYLES: &[(PlotLineStyle, &str)] = &[
    (PlotLineStyle::Solid, "Solid"),
    (PlotLineStyle::Dashed, "Dashed"),
    (PlotLineStyle::Dotted, "Dotted"),
    (PlotLineStyle::DashDot, "Dash Dot"),
];

/// Point symbol shapes offered by the Plots Ribbon tab.
pub const PLOT_SYMBOLS: &[(PlotSymbolKind, &str)] = &[
    (PlotSymbolKind::Circle, "Circle"),
    (PlotSymbolKind::Square, "Square"),
    (PlotSymbolKind::Diamond, "Diamond"),
    (PlotSymbolKind::Cross, "Cross"),
    (PlotSymbolKind::Plus, "Plus"),
    (PlotSymbolKind::Triangle, "Triangle"),
];

/// Surface and contour colormap palettes offered by the Plots Ribbon tab.
pub const PLOT_COLORMAPS: &[(PlotColorMap, &str)] = &[
    (PlotColorMap::Rainbow, "Rainbow"),
    (PlotColorMap::Grayscale, "Grayscale"),
    (PlotColorMap::Gamma, "Gamma"),
    (PlotColorMap::Topographical, "Topographical"),
    (PlotColorMap::Blue, "Blue"),
    (PlotColorMap::Red, "Red"),
    (PlotColorMap::Green, "Green"),
    (PlotColorMap::None, "None"),
];

/// Numeric result formatting style selectable from the Formatting ribbon tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum NumberFormatStyle {
    /// Automatic decimal or scientific notation based on magnitude thresholds.
    #[default]
    General,
    /// Fixed number of decimal places without scientific notation.
    Decimal,
    /// Forced scientific notation (`a × 10^b`).
    Scientific,
    /// Engineering notation (base-10 exponent rounded down to a multiple of 3).
    Engineering,
}

impl NumberFormatStyle {
    /// All number formatting styles in display order.
    pub const ALL: &'static [Self] = &[
        Self::General,
        Self::Decimal,
        Self::Scientific,
        Self::Engineering,
    ];

    /// Human-readable label shown in the formatting selector.
    pub const fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Decimal => "Decimal",
            Self::Scientific => "Scientific",
            Self::Engineering => "Engineering",
        }
    }
}

/// Structural math operators available in the Ribbon operator palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OperatorPaletteKind {
    /// Variable or function definition (`:=`).
    Define,
    /// Symbolic/numeric evaluation (`=`).
    Evaluate,
    /// Vertical stacked fraction (`a/b`).
    Fraction,
    /// Superscript exponent (`xⁿ`).
    Power,
    /// Square root radical (`√x`).
    Sqrt,
    /// General nth-root radical (`ⁿ√x`).
    NthRoot,
    /// Absolute value bars (`|x|`).
    Abs,
    /// Grouping parentheses (`(x)`).
    Parens,
    /// Two-dimensional matrix template (`[ ]`).
    Matrix,
    /// Column vector template.
    Vector,
    /// Array/matrix subscript index (`xᵢ`).
    Index,
    /// Range variable operator (`a..b`).
    Range,
    /// Boolean equality comparison (`=`).
    Equal,
    /// Boolean inequality comparison (`≠`).
    NotEqual,
    /// Less-than-or-equal comparison (`≤`).
    LessEqual,
    /// Greater-than-or-equal comparison (`≥`).
    GreaterEqual,
}

/// Metadata for a single entry in [`OPERATOR_PALETTE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OperatorPaletteItem {
    /// Operator variant emitted in [`RibbonAction::InsertOperator`].
    pub kind: OperatorPaletteKind,
    /// Short visual glyph displayed on the palette button.
    pub glyph: &'static str,
    /// Descriptive tooltip/menu label.
    pub label: &'static str,
    /// Mathcad-style keyboard shortcut hint.
    pub shortcut: &'static str,
}

/// Metadata for a single entry in [`GREEK_PALETTE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GreekSymbolItem {
    /// Unicode Greek letter inserted into the expression.
    pub glyph: char,
    /// English name of the Greek letter (e.g. `"alpha"`, `"Omega"`).
    pub name: &'static str,
    /// Latin key that converts to [`Self::glyph`] via `Ctrl+G`
    /// ([`crate::greek::latin_to_greek`]).
    pub latin_key: char,
    /// `true` for uppercase Greek letters, `false` for lowercase.
    pub uppercase: bool,
}

/// Engineering discipline grouping for [`UNIT_PALETTE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnitCategory {
    /// Distance and spatial length units.
    Length,
    /// Mass units.
    Mass,
    /// Time duration units.
    Time,
    /// Mechanical force units.
    Force,
    /// Work and thermal energy units.
    Energy,
    /// Rate of energy transfer (power) units.
    Power,
    /// Pressure and mechanical stress units.
    Pressure,
    /// Absolute and relative temperature units.
    Temperature,
    /// Electrical and frequency units.
    Electrical,
    /// Plane angle units.
    Angle,
    /// Area units.
    Area,
    /// Distributed line load and stiffness units.
    ForcePerLength,
    /// Force per volume (specific weight) units.
    UnitWeight,
    /// Moment and torque units.
    Torque,
    /// Volumetric flow rate units.
    FlowRate,
    /// Dynamic and kinematic viscosity units.
    Viscosity,
    /// Magnetic field units.
    Magnetic,
    /// Currency, catalytic activity and natural-constant units.
    Other,
}

impl UnitCategory {
    /// All unit categories in palette display order.
    pub const ALL: &'static [Self] = &[
        Self::Length,
        Self::Mass,
        Self::Time,
        Self::Force,
        Self::Energy,
        Self::Power,
        Self::Pressure,
        Self::Temperature,
        Self::Electrical,
        Self::Angle,
        Self::Area,
        Self::ForcePerLength,
        Self::UnitWeight,
        Self::Torque,
        Self::FlowRate,
        Self::Viscosity,
        Self::Magnetic,
        Self::Other,
    ];

    /// Human-readable category heading.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Length => "Length",
            Self::Mass => "Mass",
            Self::Time => "Time",
            Self::Force => "Force",
            Self::Energy => "Energy",
            Self::Power => "Power",
            Self::Pressure => "Pressure",
            Self::Temperature => "Temperature",
            Self::Electrical => "Electrical",
            Self::Angle => "Angle",
            Self::Area => "Area",
            Self::ForcePerLength => "Force per Length",
            Self::UnitWeight => "Unit Weight",
            Self::Torque => "Torque",
            Self::FlowRate => "Volume Flow",
            Self::Viscosity => "Viscosity",
            Self::Magnetic => "Magnetic",
            Self::Other => "Other",
        }
    }
}

/// Metadata for a single unit entry in [`UNIT_PALETTE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UnitPaletteItem {
    /// Canonical unit symbol recognized by [`mathcrab_core::lookup_unit_info`].
    pub symbol: &'static str,
    /// Human-readable unit name.
    pub label: &'static str,
    /// Category under which the unit is grouped.
    pub category: UnitCategory,
}

/// Actions emitted by the Ribbon, Quick-Access toolbar, and Status bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RibbonAction {
    /// Create a new blank worksheet.
    New,
    /// Open an existing worksheet from disk.
    Open,
    /// Save the active worksheet.
    Save,
    /// Save the active worksheet to a new path.
    SaveAs,
    /// Export all pages of the worksheet to PDF.
    ExportPdfAll,
    /// Export only the current page to PDF.
    ExportPdfCurrent,
    /// Export the worksheet to a self-contained HTML document.
    ExportHtml,
    /// Export the worksheet to an RTF document.
    ExportRtf,
    /// Render and send the worksheet PDF to the system print dialog.
    PrintPdf,
    /// Undo the most recent document edit.
    Undo,
    /// Redo the most recently undone edit.
    Redo,
    /// Insert a new math expression region.
    InsertMath,
    /// Insert a new floating text box region.
    InsertTextBox,
    /// Insert a new full-width text block region.
    InsertTextBlock,
    /// Duplicate the currently selected region.
    DuplicateRegion,
    /// Delete the currently selected region.
    DeleteRegion,
    /// Insert a structural math operator at the active caret.
    InsertOperator(OperatorPaletteKind),
    /// Insert a Greek symbol at the active caret.
    InsertGreek(char),
    /// Insert a unit symbol at the active caret.
    InsertUnit(&'static str),
    /// Change the numeric result formatting style.
    SetNumberFormat(NumberFormatStyle),
    /// Set display precision (clamped to `1..=15`).
    SetPrecision(usize),
    /// Toggle automatic SI derived-unit simplification (e.g. `m·kg·s^-2` → `N`).
    ToggleSimplifyUnits,
    /// Toggle Unicode superscript exponents in formatted unit suffixes.
    ToggleUnicodeExponents,
    /// Toggle visibility of the worksheet page layout grid.
    ToggleShowGrid,
    /// Append a new page to the worksheet.
    AddPage,
    /// Remove the current page from the worksheet.
    RemovePage,
    /// Navigate to the previous worksheet page.
    PrevPage,
    /// Navigate to the next worksheet page.
    NextPage,
    /// Open the Page Setup modal dialog.
    OpenPageSetup,
    /// Open the Display Settings modal dialog.
    OpenDisplaySettings,
    /// Open the Keyboard Shortcuts reference modal.
    OpenShortcutsHelp,
    /// Open the About Mathcrab dialog.
    OpenAbout,
    /// Increase worksheet zoom by one step.
    ZoomIn,
    /// Decrease worksheet zoom by one step.
    ZoomOut,
    /// Reset worksheet zoom to 100%.
    ZoomReset,
    /// Set worksheet zoom to a specific scale factor.
    SetZoom(f32),
    /// Cycle the UI color theme (System → Light → Dark).
    CycleTheme,
    /// Trigger an immediate full worksheet recalculation.
    RecalculateNow,
    /// Open the Find & Replace panel focused on the Find field (Ctrl/Cmd+F).
    OpenFind,
    /// Open the Find & Replace panel focused on the Replace field (Ctrl/Cmd+H).
    OpenReplace,
    /// Switch between Page View and Draft View.
    SetPageViewMode(PageViewMode),
    /// Select Standard or Fine worksheet grid spacing.
    SetGridSize(GridSize),
    /// Toggle the printable page frame overlay.
    TogglePageFrame,
    /// Enter Header/Footer editing for the page header band.
    EditHeader,
    /// Enter Header/Footer editing for the page footer band.
    EditFooter,
    /// Enter Header/Footer editing for the first-page header slot.
    EditFirstPageHeader,
    /// Enter Header/Footer editing for the first-page footer slot.
    EditFirstPageFooter,
    /// Insert a full-width collapsible area.
    InsertCollapsibleArea,
    /// Toggle collapse/expand of the selected collapsible area.
    ToggleAreaCollapse,
    /// Toggle border visibility of the selected collapsible area.
    ToggleAreaBorder,
    /// Toggle lock state of the selected collapsible area.
    ToggleAreaLock,
    /// Insert a forced page break.
    InsertPageBreak,
    /// Insert an image region from a PNG/JPEG file.
    InsertImage,
    /// Insert an input table defining column vectors.
    InsertInputTable,
    /// Insert a Solve Block container.
    InsertSolveBlock,
    /// Toggle the selected region's visible border.
    ToggleShowBorder,
    /// Align selected regions to an edge.
    AlignSelection(AlignmentEdge),
    /// Separate overlapping selected regions along an axis.
    SeparateSelection(SeparationAxis),
    /// Calculate pending/stale regions now (F5).
    CalculateNow,
    /// Toggle automatic worksheet recalculation.
    ToggleAutoCalculation,
    /// Toggle calculation disablement for the selected region.
    ToggleDisableRegion,
    /// Stop/cancel all pending calculations.
    StopAllCalculations,
    /// Set worksheet array ORIGIN (0 or 1).
    SetOrigin(i32),
    /// Set convergence tolerance TOL.
    SetTol(f64),
    /// Set constraint tolerance CTOL.
    SetCtol(f64),
    /// Set deterministic random seed.
    SetRandomSeed(u64),
    /// Toggle strict singularity checking.
    ToggleStrictSingularity,
    /// Toggle units and constants in symbolic evaluation.
    ToggleSymbolicUnitsConstants,
    /// Select the worksheet unit system.
    SetUnitSystem(UnitSystemSetting),
    /// Navigate failing regions (First/Previous/Next/Last Error).
    ErrorTrace(ErrorNavigation),
    /// Insert a new interactive 2D XY plot region at the insertion point.
    InsertXyPlot,
    /// Insert a new interactive polar plot region at the insertion point.
    InsertPolarPlot,
    /// Insert a new 2D contour plot region at the insertion point.
    InsertContourPlot,
    /// Insert a new interactive 3D surface/mesh/scatter plot region.
    InsertPlot3DPlot,
    /// Append a new empty trace to the active plot region.
    PlotAddTrace,
    /// Delete the active trace from the active plot region.
    PlotDeleteTrace,
    /// Change the active trace rendering style.
    PlotSetTraceStyle(PlotTraceStyle),
    /// Change the active trace line dash style.
    PlotSetLineStyle(PlotLineStyle),
    /// Change the active trace stroke thickness in points.
    PlotSetThickness(f32),
    /// Change the active trace point symbol shape.
    PlotSetSymbol(PlotSymbolKind),
    /// Change the active trace color.
    PlotSetColor(PlotColor),
    /// Toggle base-10 logarithmic scaling on the primary X (or θ) axis.
    PlotToggleLogX,
    /// Toggle base-10 logarithmic scaling on the primary Y (or radial) axis.
    PlotToggleLogY,
    /// Toggle crossed-at-origin versus boxed axes.
    PlotToggleBoxedCrossed,
    /// Toggle plot gridlines.
    PlotToggleGridlines,
    /// Add a vertical marker line at the plot midpoint or hovered X value.
    PlotAddVerticalMarker,
    /// Add a horizontal marker line at the plot midpoint or hovered Y value.
    PlotAddHorizontalMarker,
    /// Remove all marker lines from the active plot.
    PlotClearMarkers,
    /// Toggle the hover crosshair coordinate readout.
    PlotToggleCrosshair,
    /// Toggle the plot legend.
    PlotToggleLegend,
    /// Toggle inline axis-expression placeholders.
    PlotToggleAxisExpressions,
    /// Toggle the searchable All Functions side panel.
    ToggleFunctionsBrowser,
    /// Insert a built-in function call template (`name(▯, …)`) at the active
    /// math region.
    InsertFunction(&'static str),
    /// Insert a quick Data Import definition (`READCSV` / `READEXCEL`).
    InsertDataImport(DataImportKind),
    /// Pick and insert an Include Worksheet `.mcrab` region.
    InsertIncludeWorksheet,
    /// Reload included worksheet definitions and recalculate now.
    ReloadIncludes,
    /// Insert an interactive input control bound to a worksheet variable.
    InsertInputControl(InputControlTool),
    /// Insert a definite integral template.
    InsertIntegral,
    /// Insert a derivative or partial derivative template.
    InsertDerivative {
        /// True for a partial derivative.
        partial: bool,
    },
    /// Insert a summation template.
    InsertSummation,
    /// Insert a product template.
    InsertProduct,
    /// Insert a limit template.
    InsertLimit,
    /// Insert a gradient template.
    InsertGradient,
    /// Wrap the active expression with a postfix/accent operator.
    InsertPostfix(PostfixKind),
    /// Insert an infix operator with the active expression on the left.
    InsertInfix(InfixKind),
    /// Convert the current statement into a global definition (`≡`).
    InsertGlobalDefine,
    /// Insert a bold equality comparison (`=`).
    InsertBoldEqual,
    /// Toggle an equation line break (`Ctrl+Shift+Enter`) on the active
    /// binary operator.
    ToggleEquationBreak,
    /// Insert a symbolic evaluation arrow (`→`).
    InsertSymbolicEval,
    /// Prime the function name at the caret, `f′(x)`.
    InsertPrime,
    /// Insert a vertical-bar program block.
    InsertProgram,
    /// Insert a programming construct inside the program block.
    InsertProgramStatement(ProgramStatementKind),
    /// Add a keyword or modifier to the symbolic evaluation stack.
    AddSymbolicKeyword(&'static str),
    /// Remove the active keyword from the symbolic evaluation stack.
    RemoveSymbolicKeyword,
    /// Toggle `Hide LHS` on the symbolic evaluation.
    ToggleHideSymbolicLhs,
    /// Toggle `Hide Keywords` on the symbolic evaluation.
    ToggleHideSymbolicKeywords,
    /// Apply an identifier label style to the active token.
    SetLabel(IdentifierLabel),
    /// Apply a per-region (or worksheet default) result-format edit.
    ResultFormatEdit(ResultFormatEdit),
    /// Insert a matrix row above the active cell.
    MatrixInsertRowAbove,
    /// Insert a matrix row below the active cell.
    MatrixInsertRowBelow,
    /// Insert a matrix column left of the active cell.
    MatrixInsertColLeft,
    /// Insert a matrix column right of the active cell.
    MatrixInsertColRight,
    /// Delete the active matrix row.
    MatrixDeleteRow,
    /// Delete the active matrix column.
    MatrixDeleteCol,
    /// Insert a matrix of the selected visual-picker dimensions.
    MatrixSetSize {
        /// Row count.
        rows: usize,
        /// Column count.
        cols: usize,
    },
    /// Insert a matrix/vector operator shortcut.
    InsertMatrixOperator(MatrixOperatorKind),
    /// Insert a built-in math constant symbol.
    InsertConstant(&'static str),
    /// Toggle filled color bands on the active contour plot.
    PlotToggleContourFill,
    /// Toggle contour value labels on the active contour plot.
    PlotToggleContourLabels,
    /// Toggle 3D wireframe edges on the active 3D plot.
    PlotToggle3DWireframe,
    /// Toggle shaded surface fill on the active 3D plot.
    PlotToggle3DSurfaceFill,
    /// Toggle colormap surface coloring on the active 3D plot.
    PlotToggle3DColormap,
    /// Select the 3D colormap palette.
    PlotSet3DColormap(PlotColorMap),
    /// Toggle between perspective and orthographic 3D projection.
    PlotToggle3DProjection,
    /// Toggle the 3D Z-axis color bar legend.
    PlotToggle3DColorbar,
    /// Toggle contour color bar legend visibility.
    PlotToggleContourColorbar,
}

/// Pure UI state owned by the Ribbon controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RibbonState {
    /// Currently selected Ribbon tab.
    pub active_tab: RibbonTab,
    /// Selected numeric display style.
    pub number_format: NumberFormatStyle,
    /// Display precision clamped to [`MIN_PRECISION`]..=[`MAX_PRECISION`].
    pub precision: usize,
    /// Whether canonical SI base dimensions simplify to derived symbols (`N`, `Pa`, …).
    pub simplify_units: bool,
    /// Whether unit exponent suffixes render using Unicode superscripts (`m²`, `s⁻²`).
    pub unicode_exponents: bool,
}

impl Default for RibbonState {
    fn default() -> Self {
        Self {
            active_tab: RibbonTab::Math,
            number_format: NumberFormatStyle::General,
            precision: DEFAULT_PRECISION,
            simplify_units: true,
            unicode_exponents: true,
        }
    }
}

impl RibbonState {
    /// Switch the active Ribbon tab.
    pub fn select_tab(&mut self, tab: RibbonTab) {
        self.active_tab = tab;
    }

    /// Update display precision, clamping to `1..=15`.
    pub fn set_precision(&mut self, precision: usize) {
        self.precision = precision.clamp(MIN_PRECISION, MAX_PRECISION);
    }

    /// Build a [`FormatOptions`] value reflecting the current Ribbon formatting
    /// controls.
    ///
    /// - [`NumberFormatStyle::General`]: automatic notation with `precision`
    ///   significant digits.
    /// - [`NumberFormatStyle::Decimal`]: fixed `precision` decimal places with
    ///   scientific notation disabled.
    /// - [`NumberFormatStyle::Scientific`]: forced scientific notation with
    ///   `precision` significant digits.
    /// - [`NumberFormatStyle::Engineering`]: engineering notation (multiples of
    ///   3 exponent) with `precision` significant digits.
    pub fn to_format_options(&self) -> FormatOptions {
        let clamped = self.precision.clamp(MIN_PRECISION, MAX_PRECISION) as u8;
        let (fixed_decimals, scientific, engineering) = match self.number_format {
            NumberFormatStyle::General => (None, None, false),
            NumberFormatStyle::Decimal => (Some(clamped), Some(false), false),
            NumberFormatStyle::Scientific => (None, Some(true), false),
            NumberFormatStyle::Engineering => (None, None, true),
        };

        FormatOptions {
            significant_digits: clamped,
            fixed_decimals,
            scientific,
            engineering,
            simplify_units: self.simplify_units,
            unicode_exponents: self.unicode_exponents,
            ..FormatOptions::default()
        }
    }
}

/// Complete catalog of 16 structural math operators shown in the Math tab.
pub const OPERATOR_PALETTE: &[OperatorPaletteItem] = &[
    OperatorPaletteItem {
        kind: OperatorPaletteKind::Define,
        glyph: ":=",
        label: "Define",
        shortcut: ":",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::Evaluate,
        glyph: "=",
        label: "Evaluate",
        shortcut: "=",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::Fraction,
        glyph: "a/b",
        label: "Fraction",
        shortcut: "/",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::Power,
        glyph: "xⁿ",
        label: "Power",
        shortcut: "^",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::Sqrt,
        glyph: "√x",
        label: "Square Root",
        shortcut: "\\",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::NthRoot,
        glyph: "ⁿ√x",
        label: "Nth Root",
        shortcut: "Ctrl+\\",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::Abs,
        glyph: "|x|",
        label: "Absolute Value",
        shortcut: "|",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::Parens,
        glyph: "(x)",
        label: "Parentheses",
        shortcut: "(",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::Matrix,
        glyph: "[ ]",
        label: "Matrix",
        shortcut: "Ctrl+M",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::Vector,
        glyph: "[v]",
        label: "Vector",
        shortcut: "[a, b]",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::Index,
        glyph: "xᵢ",
        label: "Index",
        shortcut: "[",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::Range,
        glyph: "a..b",
        label: "Range",
        shortcut: ";",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::Equal,
        glyph: "=",
        label: "Equal",
        shortcut: "Ctrl+=",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::NotEqual,
        glyph: "≠",
        label: "Not Equal",
        shortcut: "!=",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::LessEqual,
        glyph: "≤",
        label: "Less or Equal",
        shortcut: "<=",
    },
    OperatorPaletteItem {
        kind: OperatorPaletteKind::GreaterEqual,
        glyph: "≥",
        label: "Greater or Equal",
        shortcut: ">=",
    },
];

/// Greek letter palette: all 24 lowercase letters (`α`..`ω`) plus the 10
/// distinct engineering uppercase letters (`Γ`, `Δ`, `Θ`, `Λ`, `Ξ`, `Π`, `Σ`,
/// `Φ`, `Ψ`, `Ω`). Every entry matches [`crate::greek::latin_to_greek`].
pub const GREEK_PALETTE: &[GreekSymbolItem] = &[
    // Lowercase (24)
    GreekSymbolItem {
        glyph: 'α',
        name: "alpha",
        latin_key: 'a',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'β',
        name: "beta",
        latin_key: 'b',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'γ',
        name: "gamma",
        latin_key: 'g',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'δ',
        name: "delta",
        latin_key: 'd',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'ε',
        name: "epsilon",
        latin_key: 'e',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'ζ',
        name: "zeta",
        latin_key: 'z',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'η',
        name: "eta",
        latin_key: 'h',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'θ',
        name: "theta",
        latin_key: 'q',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'ι',
        name: "iota",
        latin_key: 'i',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'κ',
        name: "kappa",
        latin_key: 'k',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'λ',
        name: "lambda",
        latin_key: 'l',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'μ',
        name: "mu",
        latin_key: 'm',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'ν',
        name: "nu",
        latin_key: 'n',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'ξ',
        name: "xi",
        latin_key: 'x',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'ο',
        name: "omicron",
        latin_key: 'o',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'π',
        name: "pi",
        latin_key: 'p',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'ρ',
        name: "rho",
        latin_key: 'r',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'σ',
        name: "sigma",
        latin_key: 's',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'τ',
        name: "tau",
        latin_key: 't',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'υ',
        name: "upsilon",
        latin_key: 'u',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'φ',
        name: "phi",
        latin_key: 'f',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'χ',
        name: "chi",
        latin_key: 'c',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'ψ',
        name: "psi",
        latin_key: 'y',
        uppercase: false,
    },
    GreekSymbolItem {
        glyph: 'ω',
        name: "omega",
        latin_key: 'w',
        uppercase: false,
    },
    // Uppercase (10)
    GreekSymbolItem {
        glyph: 'Γ',
        name: "Gamma",
        latin_key: 'G',
        uppercase: true,
    },
    GreekSymbolItem {
        glyph: 'Δ',
        name: "Delta",
        latin_key: 'D',
        uppercase: true,
    },
    GreekSymbolItem {
        glyph: 'Θ',
        name: "Theta",
        latin_key: 'Q',
        uppercase: true,
    },
    GreekSymbolItem {
        glyph: 'Λ',
        name: "Lambda",
        latin_key: 'L',
        uppercase: true,
    },
    GreekSymbolItem {
        glyph: 'Ξ',
        name: "Xi",
        latin_key: 'X',
        uppercase: true,
    },
    GreekSymbolItem {
        glyph: 'Π',
        name: "Pi",
        latin_key: 'P',
        uppercase: true,
    },
    GreekSymbolItem {
        glyph: 'Σ',
        name: "Sigma",
        latin_key: 'S',
        uppercase: true,
    },
    GreekSymbolItem {
        glyph: 'Φ',
        name: "Phi",
        latin_key: 'F',
        uppercase: true,
    },
    GreekSymbolItem {
        glyph: 'Ψ',
        name: "Psi",
        latin_key: 'Y',
        uppercase: true,
    },
    GreekSymbolItem {
        glyph: 'Ω',
        name: "Omega",
        latin_key: 'W',
        uppercase: true,
    },
];

/// Engineering unit catalog grouped by [`UnitCategory`].
///
/// Every symbol in this table is guaranteed to resolve via
/// [`mathcrab_core::lookup_unit_info`].
pub const UNIT_PALETTE: &[UnitPaletteItem] = &[
    // Length
    UnitPaletteItem {
        symbol: "m",
        label: "metre",
        category: UnitCategory::Length,
    },
    UnitPaletteItem {
        symbol: "cm",
        label: "centimetre",
        category: UnitCategory::Length,
    },
    UnitPaletteItem {
        symbol: "mm",
        label: "millimetre",
        category: UnitCategory::Length,
    },
    UnitPaletteItem {
        symbol: "km",
        label: "kilometre",
        category: UnitCategory::Length,
    },
    UnitPaletteItem {
        symbol: "in",
        label: "inch",
        category: UnitCategory::Length,
    },
    UnitPaletteItem {
        symbol: "ft",
        label: "foot",
        category: UnitCategory::Length,
    },
    UnitPaletteItem {
        symbol: "yd",
        label: "yard",
        category: UnitCategory::Length,
    },
    UnitPaletteItem {
        symbol: "mi",
        label: "mile",
        category: UnitCategory::Length,
    },
    UnitPaletteItem {
        symbol: "Angstrom",
        label: "angstrom",
        category: UnitCategory::Length,
    },
    UnitPaletteItem {
        symbol: "a₀",
        label: "Bohr radius",
        category: UnitCategory::Length,
    },
    UnitPaletteItem {
        symbol: "cubit",
        label: "cubit",
        category: UnitCategory::Length,
    },
    UnitPaletteItem {
        symbol: "furlong",
        label: "furlong",
        category: UnitCategory::Length,
    },
    UnitPaletteItem {
        symbol: "Smoot",
        label: "smoot",
        category: UnitCategory::Length,
    },
    UnitPaletteItem {
        symbol: "FIF",
        label: "feet, inches, fractions",
        category: UnitCategory::Length,
    },
    // Mass
    UnitPaletteItem {
        symbol: "kg",
        label: "kilogram",
        category: UnitCategory::Mass,
    },
    UnitPaletteItem {
        symbol: "g",
        label: "gram",
        category: UnitCategory::Mass,
    },
    UnitPaletteItem {
        symbol: "mg",
        label: "milligram",
        category: UnitCategory::Mass,
    },
    UnitPaletteItem {
        symbol: "lb",
        label: "pound mass",
        category: UnitCategory::Mass,
    },
    UnitPaletteItem {
        symbol: "oz",
        label: "ounce",
        category: UnitCategory::Mass,
    },
    UnitPaletteItem {
        symbol: "gm",
        label: "gram",
        category: UnitCategory::Mass,
    },
    // Time
    UnitPaletteItem {
        symbol: "s",
        label: "second",
        category: UnitCategory::Time,
    },
    UnitPaletteItem {
        symbol: "ms",
        label: "millisecond",
        category: UnitCategory::Time,
    },
    UnitPaletteItem {
        symbol: "min",
        label: "minute",
        category: UnitCategory::Time,
    },
    UnitPaletteItem {
        symbol: "hr",
        label: "hour",
        category: UnitCategory::Time,
    },
    UnitPaletteItem {
        symbol: "fortnight",
        label: "fortnight",
        category: UnitCategory::Time,
    },
    UnitPaletteItem {
        symbol: "hhmmss",
        label: "hours, minutes, seconds",
        category: UnitCategory::Time,
    },
    // Force
    UnitPaletteItem {
        symbol: "N",
        label: "newton",
        category: UnitCategory::Force,
    },
    UnitPaletteItem {
        symbol: "kN",
        label: "kilonewton",
        category: UnitCategory::Force,
    },
    UnitPaletteItem {
        symbol: "lbf",
        label: "pound-force",
        category: UnitCategory::Force,
    },
    UnitPaletteItem {
        symbol: "dyne",
        label: "dyne",
        category: UnitCategory::Force,
    },
    UnitPaletteItem {
        symbol: "kgf",
        label: "kilogram-force",
        category: UnitCategory::Force,
    },
    UnitPaletteItem {
        symbol: "tonnef",
        label: "metric tonne-force",
        category: UnitCategory::Force,
    },
    UnitPaletteItem {
        symbol: "kip",
        label: "kip",
        category: UnitCategory::Force,
    },
    UnitPaletteItem {
        symbol: "ozf",
        label: "ounce-force",
        category: UnitCategory::Force,
    },
    UnitPaletteItem {
        symbol: "tonf",
        label: "short ton-force",
        category: UnitCategory::Force,
    },
    // Energy
    UnitPaletteItem {
        symbol: "J",
        label: "joule",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "kJ",
        label: "kilojoule",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "MJ",
        label: "megajoule",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "BTU",
        label: "British thermal unit",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "Btu",
        label: "British thermal unit",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "BTU15",
        label: "British thermal unit (15 °C)",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "CBTU",
        label: "British thermal unit (Canadian)",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "IBTU",
        label: "British thermal unit (ISO)",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "mBTU",
        label: "British thermal unit (mean)",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "tBTU",
        label: "British thermal unit (thermochemical)",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "cal15",
        label: "calorie (15 °C)",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "cal20",
        label: "calorie (20 °C)",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "dcal",
        label: "dietary calorie",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "mcal",
        label: "calorie (mean)",
        category: UnitCategory::Energy,
    },
    UnitPaletteItem {
        symbol: "tcal",
        label: "calorie (thermochemical)",
        category: UnitCategory::Energy,
    },
    // Power
    UnitPaletteItem {
        symbol: "W",
        label: "watt",
        category: UnitCategory::Power,
    },
    UnitPaletteItem {
        symbol: "kW",
        label: "kilowatt",
        category: UnitCategory::Power,
    },
    UnitPaletteItem {
        symbol: "MW",
        label: "megawatt",
        category: UnitCategory::Power,
    },
    UnitPaletteItem {
        symbol: "hp",
        label: "horsepower",
        category: UnitCategory::Power,
    },
    UnitPaletteItem {
        symbol: "bhp",
        label: "boiler horsepower",
        category: UnitCategory::Power,
    },
    UnitPaletteItem {
        symbol: "ehp",
        label: "electric horsepower",
        category: UnitCategory::Power,
    },
    UnitPaletteItem {
        symbol: "hhp",
        label: "water horsepower",
        category: UnitCategory::Power,
    },
    UnitPaletteItem {
        symbol: "hpUK",
        label: "UK horsepower",
        category: UnitCategory::Power,
    },
    UnitPaletteItem {
        symbol: "mhp",
        label: "metric horsepower",
        category: UnitCategory::Power,
    },
    // Pressure
    UnitPaletteItem {
        symbol: "Pa",
        label: "pascal",
        category: UnitCategory::Pressure,
    },
    UnitPaletteItem {
        symbol: "kPa",
        label: "kilopascal",
        category: UnitCategory::Pressure,
    },
    UnitPaletteItem {
        symbol: "MPa",
        label: "megapascal",
        category: UnitCategory::Pressure,
    },
    UnitPaletteItem {
        symbol: "bar",
        label: "bar",
        category: UnitCategory::Pressure,
    },
    UnitPaletteItem {
        symbol: "psi",
        label: "pound per square inch",
        category: UnitCategory::Pressure,
    },
    UnitPaletteItem {
        symbol: "ksf",
        label: "kip per square foot",
        category: UnitCategory::Pressure,
    },
    UnitPaletteItem {
        symbol: "in_Hg",
        label: "inch of mercury",
        category: UnitCategory::Pressure,
    },
    // Temperature
    UnitPaletteItem {
        symbol: "°C",
        label: "degree Celsius",
        category: UnitCategory::Temperature,
    },
    UnitPaletteItem {
        symbol: "°F",
        label: "degree Fahrenheit",
        category: UnitCategory::Temperature,
    },
    UnitPaletteItem {
        symbol: "K",
        label: "kelvin",
        category: UnitCategory::Temperature,
    },
    // Electrical
    UnitPaletteItem {
        symbol: "V",
        label: "volt",
        category: UnitCategory::Electrical,
    },
    UnitPaletteItem {
        symbol: "A",
        label: "ampere",
        category: UnitCategory::Electrical,
    },
    UnitPaletteItem {
        symbol: "Ω",
        label: "ohm",
        category: UnitCategory::Electrical,
    },
    UnitPaletteItem {
        symbol: "Hz",
        label: "hertz",
        category: UnitCategory::Electrical,
    },
    UnitPaletteItem {
        symbol: "F",
        label: "farad",
        category: UnitCategory::Electrical,
    },
    UnitPaletteItem {
        symbol: "H",
        label: "henry",
        category: UnitCategory::Electrical,
    },
    UnitPaletteItem {
        symbol: "Hza",
        label: "angular hertz",
        category: UnitCategory::Electrical,
    },
    UnitPaletteItem {
        symbol: "ε₀",
        label: "vacuum permittivity",
        category: UnitCategory::Electrical,
    },
    // Angle
    UnitPaletteItem {
        symbol: "rad",
        label: "radian",
        category: UnitCategory::Angle,
    },
    UnitPaletteItem {
        symbol: "deg",
        label: "degree",
        category: UnitCategory::Angle,
    },
    UnitPaletteItem {
        symbol: "DMS",
        label: "degrees, minutes, seconds",
        category: UnitCategory::Angle,
    },
    // Area
    UnitPaletteItem {
        symbol: "barn",
        label: "barn",
        category: UnitCategory::Area,
    },
    // ForcePerLength
    UnitPaletteItem {
        symbol: "plf",
        label: "pound per linear foot",
        category: UnitCategory::ForcePerLength,
    },
    UnitPaletteItem {
        symbol: "klf",
        label: "kip per linear foot",
        category: UnitCategory::ForcePerLength,
    },
    UnitPaletteItem {
        symbol: "kpi",
        label: "kip per linear inch",
        category: UnitCategory::ForcePerLength,
    },
    // UnitWeight
    UnitPaletteItem {
        symbol: "pcf",
        label: "pound per cubic foot",
        category: UnitCategory::UnitWeight,
    },
    UnitPaletteItem {
        symbol: "pci",
        label: "pound per cubic inch",
        category: UnitCategory::UnitWeight,
    },
    // Torque
    UnitPaletteItem {
        symbol: "ft·kip",
        label: "foot kip",
        category: UnitCategory::Torque,
    },
    UnitPaletteItem {
        symbol: "in·kip",
        label: "inch kip",
        category: UnitCategory::Torque,
    },
    UnitPaletteItem {
        symbol: "in·lbf",
        label: "inch pound-force",
        category: UnitCategory::Torque,
    },
    UnitPaletteItem {
        symbol: "in·ozf",
        label: "inch ounce-force",
        category: UnitCategory::Torque,
    },
    // FlowRate
    UnitPaletteItem {
        symbol: "gpm",
        label: "gallon per minute",
        category: UnitCategory::FlowRate,
    },
    UnitPaletteItem {
        symbol: "cfm",
        label: "cubic foot per minute",
        category: UnitCategory::FlowRate,
    },
    UnitPaletteItem {
        symbol: "mgd",
        label: "million gallons per day",
        category: UnitCategory::FlowRate,
    },
    // Viscosity
    UnitPaletteItem {
        symbol: "poise",
        label: "poise",
        category: UnitCategory::Viscosity,
    },
    UnitPaletteItem {
        symbol: "stokes",
        label: "stokes",
        category: UnitCategory::Viscosity,
    },
    // Magnetic
    UnitPaletteItem {
        symbol: "G",
        label: "gauss",
        category: UnitCategory::Magnetic,
    },
    UnitPaletteItem {
        symbol: "Oe",
        label: "oersted",
        category: UnitCategory::Magnetic,
    },
    UnitPaletteItem {
        symbol: "μ₀",
        label: "vacuum permeability",
        category: UnitCategory::Magnetic,
    },
    // Other
    UnitPaletteItem {
        symbol: "c",
        label: "speed of light",
        category: UnitCategory::Other,
    },
    UnitPaletteItem {
        symbol: "katal",
        label: "katal",
        category: UnitCategory::Other,
    },
    UnitPaletteItem {
        symbol: "¤",
        label: "base currency",
        category: UnitCategory::Other,
    },
];

/// Return an iterator over all units in [`UNIT_PALETTE`] belonging to `category`.
pub fn units_in_category(category: UnitCategory) -> impl Iterator<Item = &'static UnitPaletteItem> {
    UNIT_PALETTE
        .iter()
        .filter(move |item| item.category == category)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use mathcrab_core::{is_valid_identifier, lookup_unit_info};

    use crate::greek::latin_to_greek;

    use super::*;

    #[test]
    fn ribbon_tabs_all_and_indices_are_consistent() {
        assert_eq!(RibbonTab::ALL.len(), 9);
        assert_eq!(
            RibbonTab::ALL,
            &[
                RibbonTab::Math,
                RibbonTab::InputOutput,
                RibbonTab::Functions,
                RibbonTab::MatricesTables,
                RibbonTab::Plots,
                RibbonTab::Formatting,
                RibbonTab::TextFormatting,
                RibbonTab::Calculation,
                RibbonTab::Document
            ]
        );
        assert_eq!(RibbonTab::Formatting.label(), "Math Formatting");
        assert_eq!(RibbonTab::Calculation.label(), "Calculation");
        assert_eq!(RibbonTab::Plots.label(), "Plots");
        assert_eq!(RibbonTab::Functions.label(), "Functions");
        assert_eq!(RibbonTab::InputOutput.label(), "Input/Output");
        for (expected_idx, &tab) in RibbonTab::ALL.iter().enumerate() {
            assert_eq!(tab.index(), expected_idx);
            assert!(!tab.label().is_empty());
        }
        assert_eq!(RibbonTab::TextFormatting.label(), "Text Formatting");
        assert_eq!(RibbonTab::Plots.label(), "Plots");
        assert_eq!(RibbonTab::default(), RibbonTab::Math);
        assert_eq!(InputControlTool::ALL.len(), 5);
        for &tool in InputControlTool::ALL {
            assert!(!tool.label().is_empty());
        }
        assert!(!TEXT_FONT_SIZES.is_empty());
        assert!(!TEXT_COLOR_PALETTE.is_empty());
        assert!(!TEXT_HIGHLIGHT_PALETTE.is_empty());
        for swatch in TEXT_COLOR_PALETTE.iter().chain(TEXT_HIGHLIGHT_PALETTE) {
            assert!(swatch.hex.starts_with('#'));
            assert!(!swatch.name.is_empty());
        }
    }

    #[test]
    fn number_format_styles_have_labels() {
        assert_eq!(NumberFormatStyle::ALL.len(), 4);
        for &style in NumberFormatStyle::ALL {
            assert!(!style.label().is_empty());
        }
        assert_eq!(NumberFormatStyle::default(), NumberFormatStyle::General);
    }

    #[test]
    fn operator_palette_covers_all_sixteen_operators_uniquely() {
        assert_eq!(OPERATOR_PALETTE.len(), 16);
        let mut seen = HashSet::new();
        for item in OPERATOR_PALETTE {
            assert!(
                seen.insert(item.kind),
                "duplicate operator kind in OPERATOR_PALETTE: {:?}",
                item.kind
            );
            assert!(!item.glyph.is_empty());
            assert!(!item.label.is_empty());
            assert!(!item.shortcut.is_empty());
        }
    }

    #[test]
    fn greek_palette_matches_latin_to_greek_and_valid_identifiers() {
        assert_eq!(GREEK_PALETTE.len(), 34);
        let mut seen_glyphs = HashSet::new();
        let mut seen_keys = HashSet::new();
        for item in GREEK_PALETTE {
            assert!(
                seen_glyphs.insert(item.glyph),
                "duplicate Greek glyph: {}",
                item.glyph
            );
            assert!(
                seen_keys.insert(item.latin_key),
                "duplicate Latin key: {}",
                item.latin_key
            );
            assert_eq!(
                latin_to_greek(item.latin_key),
                Some(item.glyph),
                "mismatch for {} ({})",
                item.name,
                item.latin_key
            );
            assert_eq!(
                item.latin_key.is_ascii_uppercase(),
                item.uppercase,
                "uppercase flag mismatch for {}",
                item.name
            );
            let ident = item.glyph.to_string();
            assert!(
                is_valid_identifier(&ident),
                "Greek glyph {} ({}) is not a valid identifier",
                item.glyph,
                item.name
            );
            assert!(!item.name.is_empty());
        }
    }

    #[test]
    fn unit_palette_all_resolve_in_mathcrab_core() {
        let mut seen_symbols = HashSet::new();
        for item in UNIT_PALETTE {
            assert!(
                seen_symbols.insert(item.symbol),
                "duplicate unit symbol in UNIT_PALETTE: {}",
                item.symbol
            );
            assert!(
                lookup_unit_info(item.symbol).is_some(),
                "unit symbol '{}' ({}) failed to resolve in mathcrab_core::lookup_unit_info",
                item.symbol,
                item.label
            );
            assert!(!item.label.is_empty());
        }

        for &category in UnitCategory::ALL {
            assert!(!category.label().is_empty());
            assert!(
                units_in_category(category).next().is_some(),
                "unit category {:?} has no items in UNIT_PALETTE",
                category
            );
        }
    }

    #[test]
    fn units_menu_offers_every_catalogue_unit_added_for_issue_212() {
        for symbol in [
            "DMS",
            "barn",
            "katal",
            "BTU15",
            "cal15",
            "cal20",
            "CBTU",
            "dcal",
            "Btu",
            "IBTU",
            "mBTU",
            "mcal",
            "tBTU",
            "tcal",
            "gpm",
            "cfm",
            "mgd",
            "dyne",
            "kgf",
            "tonnef",
            "kip",
            "ozf",
            "tonf",
            "pcf",
            "pci",
            "klf",
            "kpi",
            "plf",
            "Hza",
            "Angstrom",
            "a₀",
            "cubit",
            "FIF",
            "furlong",
            "in",
            "Smoot",
            "Oe",
            "G",
            "gm",
            "¤",
            "μ₀",
            "ε₀",
            "bhp",
            "ehp",
            "mhp",
            "hpUK",
            "hhp",
            "in_Hg",
            "ksf",
            "fortnight",
            "hhmmss",
            "ft·kip",
            "in·kip",
            "in·lbf",
            "in·ozf",
            "c",
            "poise",
            "stokes",
        ] {
            assert!(
                UNIT_PALETTE.iter().any(|item| item.symbol == symbol),
                "{symbol} is missing from the Units menu"
            );
        }
    }

    #[test]
    fn units_menu_symbols_can_be_typed_behind_a_number() {
        use crate::struct_editor::{MathEditAction, StructEditor};

        for item in UNIT_PALETTE {
            let mut editor = StructEditor::new_empty();
            for ch in format!("2*{}", item.symbol).chars() {
                editor.apply(MathEditAction::InsertChar(ch));
            }
            let source = editor.to_canonical_source();
            let expected = mathcrab_parser::parse_statement(&format!("2*{}", item.symbol));
            assert_eq!(
                mathcrab_parser::parse_statement(&source),
                expected,
                "{} became {source:?}",
                item.symbol
            );
        }
    }

    #[test]
    fn constants_menu_lists_every_physical_constant() {
        for constant in mathcrab_core::physical_constants() {
            assert!(
                CONSTANTS_PALETTE
                    .iter()
                    .any(|item| item.symbol == constant.symbol),
                "{} is missing from the Constants menu",
                constant.symbol
            );
        }
        // `G` is the gauss and `N` the newton, not natural constants.
        assert!(
            !CONSTANTS_PALETTE
                .iter()
                .any(|item| matches!(item.symbol, "G" | "N"))
        );
    }

    #[test]
    fn ribbon_state_tab_switching_and_precision_clamping() {
        let mut state = RibbonState::default();
        assert_eq!(state.active_tab, RibbonTab::Math);
        assert_eq!(state.precision, DEFAULT_PRECISION);

        state.select_tab(RibbonTab::Formatting);
        assert_eq!(state.active_tab, RibbonTab::Formatting);
        state.select_tab(RibbonTab::Document);
        assert_eq!(state.active_tab, RibbonTab::Document);

        state.set_precision(0);
        assert_eq!(state.precision, MIN_PRECISION);
        state.set_precision(1);
        assert_eq!(state.precision, 1);
        state.set_precision(9);
        assert_eq!(state.precision, 9);
        state.set_precision(15);
        assert_eq!(state.precision, MAX_PRECISION);
        state.set_precision(100);
        assert_eq!(state.precision, MAX_PRECISION);
    }

    #[test]
    fn ribbon_state_to_format_options_maps_all_styles_and_toggles() {
        let mut state = RibbonState {
            active_tab: RibbonTab::Formatting,
            number_format: NumberFormatStyle::General,
            precision: 6,
            simplify_units: true,
            unicode_exponents: false,
        };

        let general = state.to_format_options();
        assert_eq!(general.significant_digits, 6);
        assert_eq!(general.fixed_decimals, None);
        assert_eq!(general.scientific, None);
        assert!(!general.engineering);
        assert!(general.simplify_units);
        assert!(!general.unicode_exponents);

        state.number_format = NumberFormatStyle::Decimal;
        state.simplify_units = false;
        state.unicode_exponents = true;
        let decimal = state.to_format_options();
        assert_eq!(decimal.significant_digits, 6);
        assert_eq!(decimal.fixed_decimals, Some(6));
        assert_eq!(decimal.scientific, Some(false));
        assert!(!decimal.engineering);
        assert!(!decimal.simplify_units);
        assert!(decimal.unicode_exponents);

        state.number_format = NumberFormatStyle::Scientific;
        state.precision = 99; // even if mutated directly, to_format_options clamps
        let scientific = state.to_format_options();
        assert_eq!(scientific.significant_digits, 15);
        assert_eq!(scientific.fixed_decimals, None);
        assert_eq!(scientific.scientific, Some(true));
        assert!(!scientific.engineering);

        state.number_format = NumberFormatStyle::Engineering;
        state.precision = 0; // clamped up to 1
        let engineering = state.to_format_options();
        assert_eq!(engineering.significant_digits, 1);
        assert_eq!(engineering.fixed_decimals, None);
        assert_eq!(engineering.scientific, None);
        assert!(engineering.engineering);
    }
}
