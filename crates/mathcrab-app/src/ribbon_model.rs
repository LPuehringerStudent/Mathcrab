//! Pure, toolkit-free data model for the Mathcad-style Ribbon, operator
//! palette, Greek symbol palette, and engineering unit catalog.
//!
//! This module contains zero GUI-toolkit dependencies (`egui`/`eframe`) so all
//! ribbon state transitions, formatting option mappings, and catalog integrity
//! invariants can be tested headlessly.

use crate::icons::Icon;
use mathcrab_core::FormatOptions;
use mathcrab_document::{GridSize, PageViewMode};
use mathcrab_plot::{
    Color as PlotColor, ColorMap as PlotColorMap, LegendPosition as PlotLegendPosition,
    LineStyle as PlotLineStyle, SymbolKind as PlotSymbolKind, TickFormat as PlotTickFormat,
    TraceStyle as PlotTraceStyle,
};

use crate::calculation::{CalculationOption, UnitSystemSetting};
use crate::controls::DataImportKind;
use crate::error_tracing::ErrorNavigation;
use crate::formatting::{IdentifierLabel, ResultFormatEdit};
use crate::redefinition::RedefinitionWarnings;
use crate::region_arrange::{AlignmentEdge, SeparationAxis};
use crate::struct_editor::{MathEditAction, ProgramStatementKind};

/// Minimum display precision (significant digits or fixed decimal places).
pub const MIN_PRECISION: usize = 1;

/// Maximum display precision (significant digits or fixed decimal places).
pub const MAX_PRECISION: usize = 15;

/// Default display precision, matching the worksheet document default.
pub const DEFAULT_PRECISION: usize = 4;

/// Tabs of the Ribbon, named after what the user wants to do.
///
/// Six tabs are always there. The [contextual](Self::CONTEXTUAL) ones only
/// appear while the user works on the kind of object they are named after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RibbonTab {
    /// Everything that is placed on the page: math, text, plots, tables,
    /// solve blocks, areas, images, input controls and data files.
    #[default]
    Insert,
    /// Everything that goes into an expression: operators, calculus,
    /// matrices, functions, symbols, units, programs and symbolic keywords.
    Math,
    /// Look of text: styles, font, paragraph and links.
    Text,
    /// Look of results: number format, decimals, thresholds and matrices.
    Results,
    /// Calculation: automatic calculation, worksheet variables, unit system
    /// and errors.
    Calculate,
    /// Paper and view: page setup, headers and footers, pages, grid, theme
    /// and arrangement.
    Page,
    /// Traces and axes of the selected plot.
    Plot,
    /// Rows and columns of the matrix being edited.
    Matrix,
    /// Collapsing, locking and border of the selected area.
    Area,
    /// Content and page numbers of the header or footer being edited.
    HeaderFooter,
}

impl RibbonTab {
    /// The tabs that are always shown, in display order.
    pub const ALL: &'static [Self] = &[
        Self::Insert,
        Self::Math,
        Self::Text,
        Self::Results,
        Self::Calculate,
        Self::Page,
    ];

    /// The tabs that appear with a selection, after [`Self::ALL`].
    pub const CONTEXTUAL: &'static [Self] =
        &[Self::Plot, Self::Matrix, Self::Area, Self::HeaderFooter];

    /// Human-readable tab title.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Insert => "Insert",
            Self::Math => "Math",
            Self::Text => "Text",
            Self::Results => "Results",
            Self::Calculate => "Calculate",
            Self::Page => "Page",
            Self::Plot => "Plot",
            Self::Matrix => "Matrix",
            Self::Area => "Area",
            Self::HeaderFooter => "Header and footer",
        }
    }

    /// Whether the tab only appears with a matching selection.
    pub fn is_contextual(self) -> bool {
        Self::CONTEXTUAL.contains(&self)
    }
}

/// Interactive input-control tool offered by the Input/Output Ribbon tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputControlTool {
    /// Numeric slider control.
    Slider,
    /// Field to type a value into.
    TextBox,
    /// Boolean/numeric checkbox control.
    CheckBox,
    /// Drop-down list.
    ComboBox,
    /// List with several visible rows.
    ListBox,
    /// Mutually exclusive radio-button group.
    RadioButton,
    /// Push button.
    Button,
}

impl InputControlTool {
    /// All input-control tools in Ribbon display order.
    pub const ALL: &'static [Self] = &[
        Self::Slider,
        Self::TextBox,
        Self::CheckBox,
        Self::ComboBox,
        Self::ListBox,
        Self::RadioButton,
        Self::Button,
    ];

    /// Ribbon button label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Slider => "Slider",
            Self::TextBox => "Input field",
            Self::CheckBox => "Check box",
            Self::ComboBox => "Drop-down",
            Self::ListBox => "List box",
            Self::RadioButton => "Radio buttons",
            Self::Button => "Button",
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

/// Font sizes in points offered by the Text Ribbon tab.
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

/// Highlight color palette for the Text Ribbon tab.
pub const TEXT_HIGHLIGHT_PALETTE: &[ColorSwatch] = &[
    ColorSwatch {
        name: "No highlight",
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

/// Colors for the background of text blocks: light ones that keep text easy to
/// read, then strong ones for banners.
pub const TEXT_BACKGROUND_PALETTE: &[ColorSwatch] = &[
    ColorSwatch {
        name: "Light Yellow",
        hex: "#fff4cc",
    },
    ColorSwatch {
        name: "Light Orange",
        hex: "#fde3cf",
    },
    ColorSwatch {
        name: "Light Red",
        hex: "#fadcdc",
    },
    ColorSwatch {
        name: "Light Purple",
        hex: "#e8def3",
    },
    ColorSwatch {
        name: "Light Blue",
        hex: "#d9e8f6",
    },
    ColorSwatch {
        name: "Light Teal",
        hex: "#d5eeec",
    },
    ColorSwatch {
        name: "Light Green",
        hex: "#deefd6",
    },
    ColorSwatch {
        name: "Light Gray",
        hex: "#ececec",
    },
    ColorSwatch {
        name: "Gray",
        hex: "#bfbfbf",
    },
    ColorSwatch {
        name: "Dark Gray",
        hex: "#404040",
    },
    ColorSwatch {
        name: "Gold",
        hex: "#ffc000",
    },
    ColorSwatch {
        name: "Orange",
        hex: "#c55a11",
    },
    ColorSwatch {
        name: "Dark Red",
        hex: "#a02020",
    },
    ColorSwatch {
        name: "Dark Blue",
        hex: "#1f4e79",
    },
    ColorSwatch {
        name: "Dark Green",
        hex: "#2e6b34",
    },
];

/// Colors of the paper. All of them are light enough for black print.
pub const PAGE_BACKGROUND_PALETTE: &[ColorSwatch] = &[
    ColorSwatch {
        name: "White",
        hex: "#ffffff",
    },
    ColorSwatch {
        name: "Paper",
        hex: "#f6faf6",
    },
    ColorSwatch {
        name: "Gray",
        hex: "#ececec",
    },
    ColorSwatch {
        name: "Cream",
        hex: "#fdf8ec",
    },
    ColorSwatch {
        name: "Light Blue",
        hex: "#eef4fb",
    },
    ColorSwatch {
        name: "Light Yellow",
        hex: "#fffbe0",
    },
    ColorSwatch {
        name: "Light Orange",
        hex: "#fef1e4",
    },
    ColorSwatch {
        name: "Light Red",
        hex: "#fdeeee",
    },
    ColorSwatch {
        name: "Light Purple",
        hex: "#f4effa",
    },
    ColorSwatch {
        name: "Light Green",
        hex: "#ecf6e8",
    },
];

/// Built-in math constant offered in the Symbols menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConstantPaletteItem {
    /// Symbol inserted at the caret.
    pub symbol: &'static str,
    /// Human-readable name.
    pub label: &'static str,
}

/// Mathcad constants shown in the Symbols menu.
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
        label: "Standard gravity",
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
        label: "Planck",
    },
    ConstantPaletteItem {
        symbol: "k",
        label: "Boltzmann",
    },
    ConstantPaletteItem {
        symbol: "N_A",
        label: "Avogadro",
    },
    ConstantPaletteItem {
        symbol: "ℏ",
        label: "Reduced Planck",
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
        label: "Permeability",
    },
    ConstantPaletteItem {
        symbol: "ε_0",
        label: "Permittivity",
    },
    ConstantPaletteItem {
        symbol: "σ",
        label: "Stefan–Boltzmann",
    },
    ConstantPaletteItem {
        symbol: "R_∞",
        label: "Rydberg",
    },
    ConstantPaletteItem {
        symbol: "Φ_0",
        label: "Flux quantum",
    },
    ConstantPaletteItem {
        symbol: "R_gas",
        label: "Gas constant",
    },
    ConstantPaletteItem {
        symbol: "α",
        label: "Fine structure",
    },
];

/// Available trace line thicknesses in document points, matching Mathcad
/// Prime's `PlotLineTicknessType` menu (`0.5`, `1`, `2`, `4`, `6`).
pub const PLOT_THICKNESSES: &[f32] = &[0.5, 1.0, 2.0, 4.0, 6.0];

/// Named colors for traces and grid lines. The first ones are given to new
/// traces in this order; the others are the colors of Mathcad's plots.
pub const PLOT_COLORS: &[(&str, PlotColor)] = &[
    ("Blue", PlotColor::BLUE),
    ("Orange", PlotColor::ORANGE),
    ("Green", PlotColor::GREEN),
    ("Red", PlotColor::RED),
    ("Purple", PlotColor::PURPLE),
    ("Teal", PlotColor::TEAL),
    ("Black", PlotColor::BLACK),
    ("Gray", PlotColor::GRAY),
    ("Dark blue", PlotColor::rgb(0, 0, 139)),
    ("Bright blue", PlotColor::rgb(0, 0, 255)),
    ("Bright red", PlotColor::rgb(255, 0, 0)),
    ("Bright orange", PlotColor::rgb(255, 165, 0)),
    ("Dark green", PlotColor::rgb(0, 128, 0)),
    ("Yellow", PlotColor::rgb(255, 255, 0)),
];

/// Colors of grid lines.
pub const PLOT_GRID_COLORS: &[(&str, PlotColor)] = &[
    ("Light gray", PlotColor::LIGHT_GRAY),
    ("Gray", PlotColor::rgb(161, 163, 166)),
    ("Dark gray", PlotColor::DARK_GRAY),
    ("Blue", PlotColor::rgb(160, 196, 228)),
    ("Green", PlotColor::rgb(163, 209, 163)),
    ("Red", PlotColor::rgb(238, 170, 170)),
];

/// Backgrounds of plots; `None` shows the page.
pub const PLOT_BACKGROUNDS: &[(&str, Option<PlotColor>)] = &[
    ("None", None),
    ("White", Some(PlotColor::WHITE)),
    ("Gray", Some(PlotColor::rgb(240, 240, 240))),
    ("Blue", Some(PlotColor::rgb(234, 243, 251))),
    ("Green", Some(PlotColor::rgb(236, 246, 236))),
    ("Yellow", Some(PlotColor::rgb(255, 250, 226))),
];

/// Type of a trace with its name, icon, and what it needs or shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraceTypeChoice {
    /// The type.
    pub style: PlotTraceStyle,
    /// Name in the menu.
    pub label: &'static str,
    /// Picture of the type.
    pub icon: Icon,
    /// What the values have to be, where that is not obvious.
    pub needs: &'static str,
}

/// Every trace type, the common ones first.
pub const PLOT_TRACE_TYPES: &[TraceTypeChoice] = &[
    TraceTypeChoice {
        style: PlotTraceStyle::Lines,
        label: "Line",
        icon: Icon::PlotXy,
        needs: "",
    },
    TraceTypeChoice {
        style: PlotTraceStyle::Column,
        label: "Column",
        icon: Icon::TraceType,
        needs: "",
    },
    TraceTypeChoice {
        style: PlotTraceStyle::Bar,
        label: "Bar",
        icon: Icon::TraceBar,
        needs: "",
    },
    TraceTypeChoice {
        style: PlotTraceStyle::Stem,
        label: "Stem",
        icon: Icon::TraceStem,
        needs: "",
    },
    TraceTypeChoice {
        style: PlotTraceStyle::Step,
        label: "Step",
        icon: Icon::TraceStep,
        needs: "",
    },
    TraceTypeChoice {
        style: PlotTraceStyle::Waterfall,
        label: "Waterfall",
        icon: Icon::TraceWaterfall,
        needs: "a curve per column",
    },
    TraceTypeChoice {
        style: PlotTraceStyle::Error,
        label: "Error",
        icon: Icon::TraceError,
        needs: "2 columns: low, high",
    },
    TraceTypeChoice {
        style: PlotTraceStyle::Box,
        label: "Box",
        icon: Icon::TraceBox,
        needs: "a box per row",
    },
    TraceTypeChoice {
        style: PlotTraceStyle::Effects,
        label: "Effects",
        icon: Icon::TraceEffects,
        needs: "2 columns: low, high",
    },
];

/// Line dash styles offered by the Plots Ribbon tab.
pub const PLOT_LINE_STYLES: &[(PlotLineStyle, &str)] = &[
    (PlotLineStyle::Solid, "Solid"),
    (PlotLineStyle::Dashed, "Dashed"),
    (PlotLineStyle::Dotted, "Dotted"),
    (PlotLineStyle::DashDot, "Dash dot"),
    (PlotLineStyle::DashDotDot, "Dash dot dot"),
    (PlotLineStyle::None, "None"),
];

/// Point symbol shapes offered by the Plots Ribbon tab.
pub const PLOT_SYMBOLS: &[(PlotSymbolKind, &str)] = &[
    (PlotSymbolKind::None, "None"),
    (PlotSymbolKind::Circle, "Circle"),
    (PlotSymbolKind::Square, "Square"),
    (PlotSymbolKind::Diamond, "Diamond"),
    (PlotSymbolKind::Triangle, "Triangle"),
    (PlotSymbolKind::Star, "Star"),
    (PlotSymbolKind::HollowCircle, "Open circle"),
    (PlotSymbolKind::HollowSquare, "Open square"),
    (PlotSymbolKind::HollowDiamond, "Open diamond"),
    (PlotSymbolKind::HollowTriangle, "Open triangle"),
    (PlotSymbolKind::HollowStar, "Open star"),
    (PlotSymbolKind::Cross, "Cross"),
    (PlotSymbolKind::Plus, "Plus"),
];

/// Notations of the values on an axis.
pub const PLOT_TICK_FORMATS: &[(PlotTickFormat, &str)] = &[
    (PlotTickFormat::Automatic, "Automatic"),
    (PlotTickFormat::Decimal, "Decimal"),
    (PlotTickFormat::Scientific, "Scientific"),
    (PlotTickFormat::Engineering, "Engineering"),
];

/// Places of the legend; `None` hides it.
pub const PLOT_LEGENDS: &[(Option<PlotLegendPosition>, &str)] = &[
    (None, "No legend"),
    (Some(PlotLegendPosition::TopLeft), "Top left"),
    (Some(PlotLegendPosition::TopRight), "Top right"),
    (Some(PlotLegendPosition::BottomLeft), "Bottom left"),
    (Some(PlotLegendPosition::BottomRight), "Bottom right"),
];

/// Axis of a plot. In polar plots `X` is the angle and `Y` the radius.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlotAxis {
    /// Horizontal axis.
    X,
    /// Vertical axis.
    Y,
    /// Height of a 3D plot.
    Z,
}

/// One change to an axis of a plot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlotAxisEdit {
    /// Switch between a linear and a logarithmic scale.
    ToggleLogScale,
    /// Show or hide the grid lines at the ticks.
    ToggleGridlines,
    /// Show or hide the tick marks.
    ToggleTicks,
    /// Show or hide the values at the ticks.
    ToggleTickValues,
    /// Write the values in this notation.
    SetFormat(PlotTickFormat),
    /// Write this many decimal places, or as many as needed.
    SetDecimals(Option<u8>),
}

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
    /// Length units.
    Length,
    /// Area units.
    Area,
    /// Volume units.
    Volume,
    /// Mass units.
    Mass,
    /// Time units.
    Time,
    /// Speed, frequency and rotation units.
    Speed,
    /// Force units.
    Force,
    /// Pressure and stress units.
    Pressure,
    /// Distributed line load and stiffness units.
    ForcePerLength,
    /// Force per volume (specific weight) units.
    UnitWeight,
    /// Moment and torque units.
    Torque,
    /// Energy units.
    Energy,
    /// Power units.
    Power,
    /// Temperature units.
    Temperature,
    /// Volumetric flow rate units.
    FlowRate,
    /// Dynamic and kinematic viscosity units.
    Viscosity,
    /// Electrical units.
    Electrical,
    /// Magnetic field units.
    Magnetic,
    /// Plane and solid angle units.
    Angle,
    /// Amount, light, radiation, currency and natural-constant units.
    Other,
}

impl UnitCategory {
    /// All unit categories, in the order of the Units menu.
    pub const ALL: &'static [Self] = &[
        Self::Length,
        Self::Area,
        Self::Volume,
        Self::Mass,
        Self::Time,
        Self::Speed,
        Self::Force,
        Self::Pressure,
        Self::ForcePerLength,
        Self::UnitWeight,
        Self::Torque,
        Self::Energy,
        Self::Power,
        Self::Temperature,
        Self::FlowRate,
        Self::Viscosity,
        Self::Electrical,
        Self::Magnetic,
        Self::Angle,
        Self::Other,
    ];

    /// Human-readable category heading.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Length => "Length",
            Self::Area => "Area",
            Self::Volume => "Volume",
            Self::Mass => "Mass",
            Self::Time => "Time",
            Self::Speed => "Speed and Rotation",
            Self::Force => "Force",
            Self::Pressure => "Pressure",
            Self::ForcePerLength => "Force per Length",
            Self::UnitWeight => "Unit Weight",
            Self::Torque => "Torque",
            Self::Energy => "Energy",
            Self::Power => "Power",
            Self::Temperature => "Temperature",
            Self::FlowRate => "Volume Flow",
            Self::Viscosity => "Viscosity",
            Self::Electrical => "Electrical",
            Self::Magnetic => "Magnetic",
            Self::Angle => "Angle",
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
    /// Choose the template of a new worksheet.
    NewFromTemplate,
    /// Save the active worksheet.
    Save,
    /// Save the active worksheet to a new path.
    SaveAs,
    /// Save the active worksheet as a template.
    SaveAsTemplate,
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
    /// Cut the selection to the clipboard.
    Cut,
    /// Copy the selection to the clipboard.
    Copy,
    /// Paste from the clipboard.
    Paste,
    /// Select everything in what is being edited, or all regions.
    SelectAll,
    /// Duplicate the currently selected region.
    DuplicateRegion,
    /// Delete the currently selected region.
    DeleteRegion,
    /// Apply a structural math edit at the caret, starting a math region if none
    /// is being edited.
    EditMath(MathEditAction),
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
    /// Show the page with this index.
    GoToPage(usize),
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
    /// Calculate every block again, also those that are up to date.
    RecalculateAll,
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
    /// Show or hide the darker lines of the grid.
    ToggleMajorGrid,
    /// Set the color of the paper, or go back to the plain page.
    SetPageBackground(Option<[u8; 3]>),
    /// Add an empty line at the insertion mark.
    AddLine,
    /// Remove one empty line below the insertion mark.
    RemoveLine,
    /// Remove all empty lines between the insertion mark and the next block.
    CloseGap,
    /// Enter Header/Footer editing for the page header band.
    EditHeader,
    /// Enter Header/Footer editing for the page footer band.
    EditFooter,
    /// Insert a full-width collapsible area.
    InsertCollapsibleArea,
    /// Toggle collapse/expand of the selected collapsible area.
    ToggleAreaCollapse,
    /// Toggle border visibility of the selected collapsible area.
    ToggleAreaBorder,
    /// Toggle lock state of the selected collapsible area.
    ToggleAreaLock,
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
    /// Toggle automatic worksheet recalculation.
    ToggleAutoCalculation,
    /// Toggle calculation disablement for the selected region.
    ToggleDisableRegion,
    /// Hide or show the expression left of the arrow of a symbolic result.
    ToggleHideSymbolicLhs,
    /// Open the settings of the selected input control.
    EditControl,
    /// Open the dialog for the tag of the selected block.
    EditTag,
    /// Switch the spell check of the worksheet on or off.
    ToggleSpellCheck,
    /// Check the text in a language.
    SetProofingLanguage(crate::spelling::Language),
    /// Select the next unknown word in the text.
    NextMisspelling,
    /// Open the window with the user's own words.
    OpenDictionary,
    /// Count the right-clicked word as right in this worksheet.
    IgnoreMisspelling,
    /// Add the right-clicked word to the user's dictionary.
    AddToDictionary,
    /// Follow the link that was right-clicked.
    OpenLink,
    /// Copy the address of the link that was right-clicked.
    CopyLink,
    /// Open the dialog for the link at the cursor, or for a new one.
    EditLink,
    /// Turn the link at the cursor into plain text.
    RemoveLink,
    /// Show or hide `name :=` of the selected input control.
    ToggleControlName,
    /// Hide or show the keywords of a symbolic result.
    ToggleHideSymbolicKeywords,
    /// Stop/cancel all pending calculations.
    StopAllCalculations,
    /// Set the index of the first array element (`ORIGIN`).
    SetOrigin(i32),
    /// Set convergence tolerance TOL.
    SetTol(f64),
    /// Set constraint tolerance CTOL.
    SetCtol(f64),
    /// Set deterministic random seed.
    SetRandomSeed(u64),
    /// Switch a calculation option of the worksheet on or off.
    ToggleCalculationOption(CalculationOption),
    /// Choose which definitions of already used names are marked.
    SetRedefinitionWarnings(RedefinitionWarnings),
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
    /// Number of points at which functions are calculated, or automatic.
    PlotSetPoints(Option<usize>),
    /// Change one axis of the active plot.
    PlotEditAxis(PlotAxis, PlotAxisEdit),
    /// Change the color of the grid lines.
    PlotSetGridColor(PlotColor),
    /// Change what is behind the traces; `None` shows the page.
    PlotSetBackground(Option<PlotColor>),
    /// Show the legend at a corner, or hide it.
    PlotSetLegend(Option<PlotLegendPosition>),
    /// Edit the titles of the plot and its axes, and the names of the traces.
    PlotOpenTitles,
    /// Toggle crossed-at-origin versus boxed axes.
    PlotToggleBoxedCrossed,
    /// Add a vertical marker line at the plot midpoint or hovered X value.
    PlotAddVerticalMarker,
    /// Add a horizontal marker line at the plot midpoint or hovered Y value.
    PlotAddHorizontalMarker,
    /// Remove all marker lines from the active plot.
    PlotClearMarkers,
    /// Toggle the hover crosshair coordinate readout.
    PlotToggleCrosshair,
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
    /// Open the selected included worksheet.
    OpenInclude,
    /// Read the selected included worksheet again.
    RefreshInclude,
    /// Keep a copy of the selected included worksheet, or stop using it.
    ToggleIncludeCopy,
    /// Insert an interactive input control bound to a worksheet variable.
    InsertInputControl(InputControlTool),
    /// Insert a symbolic evaluation arrow (`→`).
    InsertSymbolicEval,
    /// Insert a vertical-bar program block.
    InsertProgram,
    /// Insert a programming construct inside the program block.
    InsertProgramStatement(ProgramStatementKind),
    /// Add a keyword or modifier to the symbolic evaluation stack.
    AddSymbolicKeyword(&'static str),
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
    /// Tab the user chose last. Use [`Self::visible_tab`] for the one to show.
    pub active_tab: RibbonTab,
    /// The always-present tab to fall back to when a contextual one disappears.
    pub base_tab: RibbonTab,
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
            active_tab: RibbonTab::default(),
            base_tab: RibbonTab::default(),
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
        if !tab.is_contextual() {
            self.base_tab = tab;
        }
    }

    /// The tab to show while the contextual tabs in `context` are available.
    ///
    /// A contextual tab stays chosen while it is hidden, so selecting another
    /// plot brings the Plot tab back.
    pub fn visible_tab(&self, context: &[RibbonTab]) -> RibbonTab {
        if self.active_tab.is_contextual() && !context.contains(&self.active_tab) {
            self.base_tab
        } else {
            self.active_tab
        }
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

const fn unit(
    symbol: &'static str,
    label: &'static str,
    category: UnitCategory,
) -> UnitPaletteItem {
    UnitPaletteItem {
        symbol,
        label,
        category,
    }
}

/// Engineering unit catalog grouped by [`UnitCategory`].
///
/// Every symbol in this table is guaranteed to resolve via
/// [`mathcrab_core::lookup_unit_info`].
pub const UNIT_PALETTE: &[UnitPaletteItem] = &[
    // Length
    unit("m", "metre", UnitCategory::Length),
    unit("cm", "centimetre", UnitCategory::Length),
    unit("mm", "millimetre", UnitCategory::Length),
    unit("μm", "micrometre", UnitCategory::Length),
    unit("nm", "nanometre", UnitCategory::Length),
    unit("km", "kilometre", UnitCategory::Length),
    unit("in", "inch", UnitCategory::Length),
    unit("ft", "foot", UnitCategory::Length),
    unit("yd", "yard", UnitCategory::Length),
    unit("mi", "mile", UnitCategory::Length),
    unit("nmi", "nautical mile", UnitCategory::Length),
    unit("mil", "mil", UnitCategory::Length),
    unit("Angstrom", "angstrom", UnitCategory::Length),
    unit("furlong", "furlong", UnitCategory::Length),
    unit("cubit", "cubit", UnitCategory::Length),
    unit("Smoot", "smoot", UnitCategory::Length),
    unit("FIF", "feet and inches", UnitCategory::Length),
    // Area
    unit("hectare", "hectare", UnitCategory::Area),
    unit("acre", "acre", UnitCategory::Area),
    unit("barn", "barn", UnitCategory::Area),
    // Volume
    unit("L", "litre", UnitCategory::Volume),
    unit("mL", "millilitre", UnitCategory::Volume),
    unit("gal", "gallon", UnitCategory::Volume),
    unit("galUK", "UK gallon", UnitCategory::Volume),
    unit("fl_oz", "fluid ounce", UnitCategory::Volume),
    unit("acre·ft", "acre foot", UnitCategory::Volume),
    // Mass
    unit("kg", "kilogram", UnitCategory::Mass),
    unit("gm", "gram", UnitCategory::Mass),
    unit("mg", "milligram", UnitCategory::Mass),
    unit("tonne", "tonne", UnitCategory::Mass),
    unit("lb", "pound", UnitCategory::Mass),
    unit("oz", "ounce", UnitCategory::Mass),
    unit("slug", "slug", UnitCategory::Mass),
    unit("ton", "short ton", UnitCategory::Mass),
    // Time
    unit("s", "second", UnitCategory::Time),
    unit("ms", "millisecond", UnitCategory::Time),
    unit("μs", "microsecond", UnitCategory::Time),
    unit("ns", "nanosecond", UnitCategory::Time),
    unit("min", "minute", UnitCategory::Time),
    unit("hr", "hour", UnitCategory::Time),
    unit("day", "day", UnitCategory::Time),
    unit("fortnight", "fortnight", UnitCategory::Time),
    unit("yr", "year", UnitCategory::Time),
    unit("hhmmss", "hours, minutes, seconds", UnitCategory::Time),
    // Speed and Rotation
    unit("kph", "kilometre per hour", UnitCategory::Speed),
    unit("mph", "mile per hour", UnitCategory::Speed),
    unit("knot", "knot", UnitCategory::Speed),
    unit("Hz", "hertz", UnitCategory::Speed),
    unit("kHz", "kilohertz", UnitCategory::Speed),
    unit("MHz", "megahertz", UnitCategory::Speed),
    unit("GHz", "gigahertz", UnitCategory::Speed),
    unit("Hza", "angular hertz", UnitCategory::Speed),
    unit("rpm", "revolutions per minute", UnitCategory::Speed),
    // Force
    unit("N", "newton", UnitCategory::Force),
    unit("kN", "kilonewton", UnitCategory::Force),
    unit("MN", "meganewton", UnitCategory::Force),
    unit("lbf", "pound-force", UnitCategory::Force),
    unit("kip", "kip", UnitCategory::Force),
    unit("ozf", "ounce-force", UnitCategory::Force),
    unit("tonf", "short ton-force", UnitCategory::Force),
    unit("kgf", "kilogram-force", UnitCategory::Force),
    unit("tonnef", "metric tonne-force", UnitCategory::Force),
    unit("dyne", "dyne", UnitCategory::Force),
    // Pressure
    unit("Pa", "pascal", UnitCategory::Pressure),
    unit("kPa", "kilopascal", UnitCategory::Pressure),
    unit("MPa", "megapascal", UnitCategory::Pressure),
    unit("GPa", "gigapascal", UnitCategory::Pressure),
    unit("bar", "bar", UnitCategory::Pressure),
    unit("atm", "standard atmosphere", UnitCategory::Pressure),
    unit("torr", "torr", UnitCategory::Pressure),
    unit("in_Hg", "inch of mercury", UnitCategory::Pressure),
    unit("psi", "pound per square inch", UnitCategory::Pressure),
    unit("psf", "pound per square foot", UnitCategory::Pressure),
    unit("ksi", "kip per square inch", UnitCategory::Pressure),
    unit("ksf", "kip per square foot", UnitCategory::Pressure),
    // Force per Length
    unit("plf", "pound per linear foot", UnitCategory::ForcePerLength),
    unit("klf", "kip per linear foot", UnitCategory::ForcePerLength),
    unit("kpi", "kip per linear inch", UnitCategory::ForcePerLength),
    // Unit Weight
    unit("pcf", "pound per cubic foot", UnitCategory::UnitWeight),
    unit("pci", "pound per cubic inch", UnitCategory::UnitWeight),
    // Torque
    unit("N·m", "newton metre", UnitCategory::Torque),
    unit("kN·m", "kilonewton metre", UnitCategory::Torque),
    unit("ft·lbf", "foot pound-force", UnitCategory::Torque),
    unit("ft·kip", "foot kip", UnitCategory::Torque),
    unit("in·lbf", "inch pound-force", UnitCategory::Torque),
    unit("in·kip", "inch kip", UnitCategory::Torque),
    unit("in·ozf", "inch ounce-force", UnitCategory::Torque),
    // Energy
    unit("J", "joule", UnitCategory::Energy),
    unit("kJ", "kilojoule", UnitCategory::Energy),
    unit("MJ", "megajoule", UnitCategory::Energy),
    unit("kW·hr", "kilowatt hour", UnitCategory::Energy),
    unit("erg", "erg", UnitCategory::Energy),
    unit("cal", "calorie", UnitCategory::Energy),
    unit("kcal", "kilocalorie", UnitCategory::Energy),
    unit("cal15", "calorie (15 °C)", UnitCategory::Energy),
    unit("cal20", "calorie (20 °C)", UnitCategory::Energy),
    unit("dcal", "dietary calorie", UnitCategory::Energy),
    unit("mcal", "calorie (mean)", UnitCategory::Energy),
    unit("tcal", "calorie (thermochemical)", UnitCategory::Energy),
    unit("BTU", "British thermal unit", UnitCategory::Energy),
    unit("Btu", "British thermal unit", UnitCategory::Energy),
    unit(
        "BTU15",
        "British thermal unit (15 °C)",
        UnitCategory::Energy,
    ),
    unit(
        "CBTU",
        "British thermal unit (Canadian)",
        UnitCategory::Energy,
    ),
    unit("IBTU", "British thermal unit (ISO)", UnitCategory::Energy),
    unit("mBTU", "British thermal unit (mean)", UnitCategory::Energy),
    unit(
        "tBTU",
        "British thermal unit (thermochemical)",
        UnitCategory::Energy,
    ),
    // Power
    unit("W", "watt", UnitCategory::Power),
    unit("kW", "kilowatt", UnitCategory::Power),
    unit("MW", "megawatt", UnitCategory::Power),
    unit("hp", "horsepower", UnitCategory::Power),
    unit("bhp", "boiler horsepower", UnitCategory::Power),
    unit("ehp", "electric horsepower", UnitCategory::Power),
    unit("hhp", "water horsepower", UnitCategory::Power),
    unit("hpUK", "UK horsepower", UnitCategory::Power),
    unit("mhp", "metric horsepower", UnitCategory::Power),
    // Temperature
    unit("°C", "degree Celsius", UnitCategory::Temperature),
    unit("°F", "degree Fahrenheit", UnitCategory::Temperature),
    unit("K", "kelvin", UnitCategory::Temperature),
    unit("°R", "degree Rankine", UnitCategory::Temperature),
    // Volume Flow
    unit("gpm", "gallon per minute", UnitCategory::FlowRate),
    unit("cfm", "cubic foot per minute", UnitCategory::FlowRate),
    unit("mgd", "million gallons per day", UnitCategory::FlowRate),
    // Viscosity
    unit("poise", "poise", UnitCategory::Viscosity),
    unit("stokes", "stokes", UnitCategory::Viscosity),
    // Electrical
    unit("A", "ampere", UnitCategory::Electrical),
    unit("mA", "milliampere", UnitCategory::Electrical),
    unit("V", "volt", UnitCategory::Electrical),
    unit("mV", "millivolt", UnitCategory::Electrical),
    unit("kV", "kilovolt", UnitCategory::Electrical),
    unit("Ω", "ohm", UnitCategory::Electrical),
    unit("kΩ", "kiloohm", UnitCategory::Electrical),
    unit("MΩ", "megaohm", UnitCategory::Electrical),
    unit("S", "siemens", UnitCategory::Electrical),
    unit("C", "coulomb", UnitCategory::Electrical),
    unit("F", "farad", UnitCategory::Electrical),
    unit("μF", "microfarad", UnitCategory::Electrical),
    unit("nF", "nanofarad", UnitCategory::Electrical),
    unit("pF", "picofarad", UnitCategory::Electrical),
    unit("H", "henry", UnitCategory::Electrical),
    unit("mH", "millihenry", UnitCategory::Electrical),
    // Magnetic
    unit("T", "tesla", UnitCategory::Magnetic),
    unit("Wb", "weber", UnitCategory::Magnetic),
    unit("G", "gauss", UnitCategory::Magnetic),
    unit("Oe", "oersted", UnitCategory::Magnetic),
    // Angle
    unit("rad", "radian", UnitCategory::Angle),
    unit("deg", "degree", UnitCategory::Angle),
    unit("arcmin", "minute of arc", UnitCategory::Angle),
    unit("arcsec", "second of arc", UnitCategory::Angle),
    unit("rev", "revolution", UnitCategory::Angle),
    unit("sr", "steradian", UnitCategory::Angle),
    unit("DMS", "degrees, minutes, seconds", UnitCategory::Angle),
    // Other
    unit("mol", "mole", UnitCategory::Other),
    unit("katal", "katal", UnitCategory::Other),
    unit("cd", "candela", UnitCategory::Other),
    unit("lm", "lumen", UnitCategory::Other),
    unit("lx", "lux", UnitCategory::Other),
    unit("Bq", "becquerel", UnitCategory::Other),
    unit("Gy", "gray", UnitCategory::Other),
    unit("Sv", "sievert", UnitCategory::Other),
    unit("¤", "base currency", UnitCategory::Other),
    unit("a₀", "Bohr radius", UnitCategory::Other),
    unit("c", "speed of light", UnitCategory::Other),
    unit("ε₀", "vacuum permittivity", UnitCategory::Other),
    unit("μ₀", "vacuum permeability", UnitCategory::Other),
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
    fn ribbon_tabs_are_named_and_split_into_fixed_and_contextual() {
        let labels: Vec<_> = RibbonTab::ALL.iter().map(|tab| tab.label()).collect();
        assert_eq!(
            labels,
            ["Insert", "Math", "Text", "Results", "Calculate", "Page"]
        );
        assert!(RibbonTab::ALL.iter().all(|tab| !tab.is_contextual()));
        assert!(RibbonTab::CONTEXTUAL.iter().all(|tab| tab.is_contextual()));
        assert_eq!(RibbonTab::default(), RibbonTab::Insert);
        assert_eq!(InputControlTool::ALL.len(), 7);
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
                item.symbol
                    .split('·')
                    .all(|part| lookup_unit_info(part).is_some()),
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
        assert_eq!(state.active_tab, RibbonTab::Insert);
        assert_eq!(state.precision, DEFAULT_PRECISION);

        // A contextual tab hides with its selection and comes back with it.
        state.select_tab(RibbonTab::Page);
        state.select_tab(RibbonTab::Plot);
        assert_eq!(state.visible_tab(&[RibbonTab::Plot]), RibbonTab::Plot);
        assert_eq!(state.visible_tab(&[]), RibbonTab::Page);
        assert_eq!(state.visible_tab(&[RibbonTab::Area]), RibbonTab::Page);
        assert_eq!(state.visible_tab(&[RibbonTab::Plot]), RibbonTab::Plot);
        state.select_tab(RibbonTab::Math);
        assert_eq!(state.visible_tab(&[RibbonTab::Plot]), RibbonTab::Math);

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
            active_tab: RibbonTab::Results,
            base_tab: RibbonTab::Results,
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
