//! Catalog of the math operators offered by the Ribbon's picture menus.
//!
//! Each [`MathTile`] names one [`MathEditAction`]. The menus insert that action
//! and also draw their icon from it ([`MathTile::preview`]), so a tile always
//! shows exactly what it inserts.
//!
//! Names and grouping follow the operator gallery of Mathcad Prime 12.

use mathcrab_core::{CompareOp, LogicalOp};

use crate::struct_editor::{InfixKind, MathEditAction, PostfixKind, StructEditor};

/// One operator in a picture menu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MathTile {
    /// Name shown under the icon.
    pub name: &'static str,
    /// Keys that insert the operator while editing math; may be empty.
    pub shortcut: &'static str,
    /// One-sentence description shown on hover.
    pub hint: &'static str,
    /// Edit performed when the tile is chosen.
    pub action: MathEditAction,
    /// Edits applied to a blank expression before [`Self::action`] to draw the
    /// icon, for operators that need an existing expression to act on.
    pub setup: &'static [MathEditAction],
}

impl MathTile {
    /// A blank expression with the operator inserted.
    pub fn preview(&self) -> StructEditor {
        let mut editor = StructEditor::new_empty();
        for action in self.setup {
            editor.apply(*action);
        }
        editor.apply(self.action);
        editor
    }

    /// Whether `query` occurs in the name, shortcut or description.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        [self.name, self.shortcut, self.hint]
            .iter()
            .any(|text| text.to_lowercase().contains(&query))
    }
}

/// Titled group of [`MathTile`]s, in alphabetical order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MathTileSection {
    /// Heading above the tiles.
    pub title: &'static str,
    /// Tiles in display order.
    pub tiles: &'static [MathTile],
}

const fn tile(
    name: &'static str,
    shortcut: &'static str,
    hint: &'static str,
    action: MathEditAction,
) -> MathTile {
    MathTile {
        name,
        shortcut,
        hint,
        action,
        setup: &[],
    }
}

/// The Calculus menu.
pub const CALCULUS_TILES: &[MathTileSection] = &[
    MathTileSection {
        title: "Derivatives",
        tiles: &[
            tile(
                "Derivative",
                "Ctrl+Shift+D",
                "Derivative of an expression with respect to a variable",
                MathEditAction::InsertDerivative { partial: false },
            ),
            tile(
                "Gradient",
                "Ctrl+Shift+G",
                "Vector of partial derivatives of a function",
                MathEditAction::InsertGradient,
            ),
            tile(
                "Partial derivative",
                "Ctrl+D",
                "Partial derivative with respect to one variable",
                MathEditAction::InsertDerivative { partial: true },
            ),
            MathTile {
                name: "Prime",
                shortcut: "Ctrl+'",
                hint: "Derivative of a function of one variable; repeat for higher orders",
                action: MathEditAction::InsertPrime,
                setup: &[MathEditAction::InsertChar('f')],
            },
        ],
    },
    MathTileSection {
        title: "Integrals and limits",
        tiles: &[
            tile(
                "Integral",
                "Ctrl+Shift+I",
                "Integral of an expression between two limits",
                MathEditAction::InsertIntegral,
            ),
            tile(
                "Limit",
                "Ctrl+L",
                "Limit of an expression as a variable approaches a value",
                MathEditAction::InsertLimit,
            ),
        ],
    },
    MathTileSection {
        title: "Sums and products",
        tiles: &[
            tile(
                "Product",
                "Ctrl+Shift+3",
                "Product of an expression over a range",
                MathEditAction::InsertProduct,
            ),
            tile(
                "Summation",
                "Ctrl+Shift+4",
                "Sum of an expression over a range",
                MathEditAction::InsertSummation,
            ),
        ],
    },
];

/// The Operators menu.
pub const OPERATOR_TILES: &[MathTileSection] = &[
    MathTileSection {
        title: "Definition and evaluation",
        tiles: &[
            tile(
                "Definition",
                ":",
                "Assign a value or an expression to a name",
                MathEditAction::InsertChar(':'),
            ),
            tile(
                "Evaluation",
                "=",
                "Show the numeric result of an expression",
                MathEditAction::InsertChar('='),
            ),
            tile(
                "Global definition",
                "Ctrl+Shift+~",
                "Assign a value that is valid in the whole worksheet",
                MathEditAction::InsertGlobalDefine,
            ),
        ],
    },
    MathTileSection {
        title: "Algebra",
        tiles: &[
            tile(
                "Absolute value",
                "|",
                "Absolute value of a number, or determinant of a matrix",
                MathEditAction::InsertChar('|'),
            ),
            tile(
                "Addition",
                "+",
                "Sum of two values",
                MathEditAction::InsertChar('+'),
            ),
            tile(
                "Division",
                "/",
                "Fraction with a numerator and a denominator",
                MathEditAction::InsertChar('/'),
            ),
            MathTile {
                name: "Equation break",
                shortcut: "Ctrl+Shift+Enter",
                hint: "Continue a long expression on the next line at the current operator",
                action: MathEditAction::ToggleEquationBreak,
                setup: &[MathEditAction::InsertChar('+')],
            },
            tile(
                "Factorial",
                "!",
                "Factorial of a non-negative integer",
                MathEditAction::InsertPostfix(PostfixKind::Factorial),
            ),
            tile(
                "Multiplication",
                "*",
                "Product of two values, or dot product of two vectors",
                MathEditAction::InsertChar('*'),
            ),
            tile(
                "Nth root",
                "Ctrl+\\",
                "Root of any order",
                MathEditAction::NthRoot,
            ),
            tile(
                "Parentheses",
                "(",
                "Group part of an expression",
                MathEditAction::InsertChar('('),
            ),
            tile(
                "Percent",
                "%",
                "Multiply a value by 0.01",
                MathEditAction::InsertPostfix(PostfixKind::Percent),
            ),
            tile(
                "Power",
                "^",
                "Raise a value to an exponent",
                MathEditAction::InsertChar('^'),
            ),
            tile(
                "Square root",
                "\\",
                "Square root of a value",
                MathEditAction::InsertChar('\\'),
            ),
            MathTile {
                name: "Subtraction",
                shortcut: "-",
                hint: "Difference of two values, or negation of one",
                action: MathEditAction::InsertChar('-'),
                setup: &[MathEditAction::InsertChar('x')],
            },
        ],
    },
    MathTileSection {
        title: "Comparison and logic",
        tiles: &[
            tile(
                "And",
                "Ctrl+Shift+7",
                "1 if both sides are true, otherwise 0",
                MathEditAction::InsertLogical(LogicalOp::And),
            ),
            tile(
                "Equal to",
                "Ctrl+=",
                "1 if both sides are equal, otherwise 0; also used for constraints",
                MathEditAction::InsertBoldEqual,
            ),
            tile(
                "Exclusive or",
                "Ctrl+Shift+5",
                "1 if exactly one side is true, otherwise 0",
                MathEditAction::InsertInfix(InfixKind::Xor),
            ),
            tile(
                "Greater or equal",
                "Ctrl+0",
                "1 if the left side is greater than or equal to the right side",
                MathEditAction::InsertCompare(CompareOp::Ge),
            ),
            tile(
                "Greater than",
                ">",
                "1 if the left side is greater than the right side",
                MathEditAction::InsertCompare(CompareOp::Gt),
            ),
            tile(
                "Is element of",
                "",
                "1 if a value belongs to a number set",
                MathEditAction::InsertInfix(InfixKind::ElementOf),
            ),
            tile(
                "Less or equal",
                "Ctrl+9",
                "1 if the left side is less than or equal to the right side",
                MathEditAction::InsertCompare(CompareOp::Le),
            ),
            tile(
                "Less than",
                "<",
                "1 if the left side is less than the right side",
                MathEditAction::InsertCompare(CompareOp::Lt),
            ),
            tile(
                "Not",
                "Ctrl+Shift+1",
                "1 if a value is false, otherwise 0",
                MathEditAction::InsertNot,
            ),
            tile(
                "Not equal",
                "",
                "1 if both sides differ, otherwise 0",
                MathEditAction::InsertCompare(CompareOp::Ne),
            ),
            tile(
                "Or",
                "Ctrl+Shift+2",
                "1 if at least one side is true, otherwise 0",
                MathEditAction::InsertLogical(LogicalOp::Or),
            ),
        ],
    },
    MathTileSection {
        title: "Complex numbers",
        tiles: &[
            tile(
                "Conjugate",
                "Ctrl+Shift+9",
                "Complex conjugate of a number",
                MathEditAction::InsertPostfix(PostfixKind::Conjugate),
            ),
            tile(
                "Polar",
                "",
                "Complex number from a magnitude and an angle",
                MathEditAction::InsertInfix(InfixKind::Polar),
            ),
        ],
    },
    MathTileSection {
        title: "Names, vectors and ranges",
        tiles: &[
            tile(
                "Index",
                "[",
                "One element of a vector or matrix",
                MathEditAction::InsertChar('['),
            ),
            tile(
                "Range",
                "..",
                "Sequence of values from a start to an end",
                MathEditAction::InsertRange,
            ),
            MathTile {
                name: "Subscript",
                shortcut: "Ctrl+-",
                hint: "Continue a name as a subscript, or return to the line",
                action: MathEditAction::ToggleSubscript,
                setup: &[MathEditAction::InsertChar('x')],
            },
            tile(
                "Vector",
                "",
                "Column vector with two elements",
                MathEditAction::InsertVector,
            ),
        ],
    },
];

/// Operators of the Matrices menu. `|` is also the determinant of a matrix, and
/// `[` picks one element; both are in [`OPERATOR_TILES`].
pub const MATRIX_TILES: &[MathTileSection] = &[MathTileSection {
    title: "Matrix and vector operators",
    tiles: &[
        tile(
            "Column",
            "Ctrl+Shift+C",
            "One column of a matrix",
            MathEditAction::InsertInfix(InfixKind::MatrixColumn),
        ),
        tile(
            "Cross product",
            "Ctrl+8",
            "Cross product of two vectors with three elements",
            MathEditAction::InsertInfix(InfixKind::Cross),
        ),
        tile(
            "Determinant",
            "",
            "Determinant of a square matrix",
            MathEditAction::InsertPostfix(PostfixKind::Determinant),
        ),
        tile(
            "Inverse",
            "",
            "Inverse of a square matrix",
            MathEditAction::InsertPostfix(PostfixKind::Inverse),
        ),
        tile(
            "Row",
            "Ctrl+Shift+R",
            "One row of a matrix",
            MathEditAction::InsertInfix(InfixKind::MatrixRow),
        ),
        tile(
            "Transpose",
            "Ctrl+Shift+T",
            "Swap the rows and columns of a matrix",
            MathEditAction::InsertPostfix(PostfixKind::Transpose),
        ),
        tile(
            "Vector sum",
            "",
            "Sum of all elements of a vector",
            MathEditAction::InsertPostfix(PostfixKind::VectorSum),
        ),
        tile(
            "Vectorize",
            "Ctrl+Shift+6",
            "Apply an expression to each element separately",
            MathEditAction::InsertPostfix(PostfixKind::Vectorize),
        ),
    ],
}];

#[cfg(test)]
mod tests {
    use super::*;

    fn menus() -> [&'static [MathTileSection]; 3] {
        [CALCULUS_TILES, MATRIX_TILES, OPERATOR_TILES]
    }

    fn tiles() -> impl Iterator<Item = &'static MathTile> {
        menus()
            .into_iter()
            .flatten()
            .flat_map(|section| section.tiles)
    }

    #[test]
    fn sections_are_alphabetical_and_names_are_unique() {
        for section in menus().into_iter().flatten() {
            let names: Vec<String> = section
                .tiles
                .iter()
                .map(|tile| tile.name.to_lowercase())
                .collect();
            let mut sorted = names.clone();
            sorted.sort();
            assert_eq!(names, sorted, "section {:?}", section.title);
        }
        let mut names: Vec<_> = tiles().map(|tile| tile.name).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn every_tile_changes_a_blank_expression() {
        for tile in tiles() {
            let mut before = StructEditor::new_empty();
            for action in tile.setup {
                before.apply(*action);
            }
            assert_ne!(
                before.stmt(),
                tile.preview().stmt(),
                "{} inserts nothing",
                tile.name
            );
        }
    }

    #[test]
    fn search_covers_name_shortcut_and_description() {
        let found = |query: &str| -> Vec<&str> {
            tiles()
                .filter(|tile| tile.matches(query))
                .map(|tile| tile.name)
                .collect()
        };
        assert_eq!(found("factorial"), ["Factorial"]);
        assert_eq!(found("CTRL+L"), ["Limit"]);
        assert!(found("fraction").contains(&"Division"));
        assert!(found("no such operator").is_empty());
    }
}
