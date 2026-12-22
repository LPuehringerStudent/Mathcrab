# Math typesetting and layout conventions

This document defines the layout model implemented by `crates/mathcrab-render`.
The crate is toolkit- and font-independent: it has no GUI, font or shaping
dependency, uses no `unsafe`, and only depends on `mathcrab-core` for the
expression AST. The model is intended to be the single source of truth for
typeset geometry used by a future GUI and headless tests.

## Coordinate space and metrics

- All lengths are in document points (`1 pt = 1/72 in`) stored as `f32`.
- The origin of every box is its top-left corner; `x` grows right and `y` grows
  down. Layout is independent of zoom and screen DPI.
- Every node stores a `Metrics` value:

  | Metric     | Type       | Meaning                                            |
  |------------|------------|----------------------------------------------------|
  | `width`    | `Width`    | Horizontal advance of the box.                     |
  | `height`   | `Height`   | Full vertical extent of the box.                   |
  | `baseline` | `Baseline` | Distance from the top edge down to the text baseline. |

  `Metrics::ascent()` returns `baseline`; `Metrics::descent()` returns
  `height - baseline`.
- Every box produced by the crate has finite, non-negative `width`, `height`
  and `baseline`, with `baseline <= height`. Custom shaper output and invalid
  style values are clamped at the boundaries so this invariant always holds.
- The public tree types are `Box` (aliased as `LayoutBox` in signatures),
  `Text`, `Row`, `Fraction`, `Superscript`, `Subscript`, `Radical` and `Matrix`.
  `Box` is also re-exported at the crate root and deliberately shadows
  `std::boxed::Box`; use `std::boxed::Box` when constructing `Expr` values in
  the same scope.

## Layout style

`LayoutStyle` carries the base font size in points and all spacing ratios in
`em` units (multiples of the base font size), so changing `font_size` scales the
whole layout uniformly.

| Field                      | Default | Unit | Meaning                                              |
|----------------------------|---------|------|------------------------------------------------------|
| `font_size`                | `12.0`  | pt   | Base font size.                                      |
| `script_scale`             | `0.7`   | em   | Font-size multiplier for superscripts and subscripts.|
| `operator_gap`             | `0.25`  | em   | Gap around binary row operators.                     |
| `fraction_gap`             | `0.15`  | em   | Clearance on each side of a fraction bar.            |
| `fraction_padding`         | `0.1`   | em   | Horizontal padding on each side of a fraction.       |
| `fraction_rule_thickness`  | `0.06`  | em   | Fraction bar thickness.                              |
| `script_shift`             | `0.4`   | em   | Upward baseline shift of a superscript.              |
| `subscript_shift`          | `0.2`   | em   | Downward baseline shift of a subscript.              |
| `radical_gap`              | `0.15`  | em   | Horizontal gap between radical sign and radicand.    |
| `radical_clearance`        | `0.15`  | em   | Vertical clearance between overbar and radicand.     |
| `radical_sign_width`       | `0.7`   | em   | Nominal width reserved for the radical sign.         |
| `radical_rule_thickness`   | `0.06`  | em   | Radical overbar thickness.                           |
| `matrix_column_gap`        | `0.8`   | em   | Horizontal gap between matrix columns.               |
| `matrix_row_gap`           | `0.4`   | em   | Vertical gap between matrix rows.                    |
| `italic_identifiers`       | `true`  | flag | Draw identifiers in italic.                          |

`LayoutStyle::new(font_size)` and `LayoutStyle::with_font_size` build styles from
the defaults. Invalid values (negative, infinite or NaN) are treated as zero by
the layout engine. `italic_identifiers` affects only the `TextStyle` stored on
`Text` nodes, not deterministic metrics.

## Deterministic text metrics

`layout(expr, style)` uses `DeterministicShaper` so tests, CLI tooling and
geometry assertions never depend on installed fonts:

- width = `chars * advance_ratio * font_size`, where `chars` is the number of
  Unicode scalar values in the run (`advance_ratio = 0.6`);
- ascent/baseline = `ascent_ratio * font_size` (`0.8`);
- descent = `descent_ratio * font_size` (`0.2`);
- height = `(ascent_ratio + descent_ratio) * font_size` (6-point-wide, 12-point
  tall, 9.6-point baseline for a one-character run at 12 pt).

`layout_with_shaper(expr, style, &shaper)` accepts any `TextShaper`
implementation for app-side font metrics. The layout engine passes the raw
text, the effective font size (including script scaling) and the `TextStyle`.
Negative or non-finite shaper results are clamped; the shaper only supplies
metrics, never glyph handles.

`Text` nodes also carry `source: Option<Range<usize>>`. The current core AST has
no source spans, so the layout engine emits `None`; the field is reserved for a
source-mapped editor layer.

## AST mapping

`layout(expr: &Expr, style: &LayoutStyle) -> LayoutBox` maps the current AST as
follows:

| AST node                         | Layout node(s)                                                                 |
|----------------------------------|--------------------------------------------------------------------------------|
| `Expr::Number(n)`                | `Text` with canonical number text (`-0.0` renders as `0`), normal style.       |
| `Expr::Ident(s)`                 | `Text` with `s`, italic when `italic_identifiers` is set (default).            |
| `Expr::Neg(e)`                   | `Row` of `Text("−")` (`U+2212`) and the operand, possibly parenthesized.       |
| `Expr::Call{name, args}`         | `Row` of name, `(`, comma-separated args and `)`; name is upright.              |
| `sqrt(x)` (one argument)         | `Radical` with no index.                                                        |
| `Expr::Binary{op: Add/Sub/Mul}`  | `Row` of left operand, operator glyph (`+`, `−`, `·`), right operand.          |
| `Expr::Binary{op: Div}`          | `Fraction` with numerator on top and denominator below.                         |
| `Expr::Binary{op: Pow}`          | `Superscript` with the exponent laid out at `font_size * script_scale`.         |

Notes:

- Call arguments are separated by a single `Text(", ")` run. Nested calls are
  laid out recursively. `sqrt` only becomes a `Radical` when called with exactly
  one argument; `sqrt()` and `sqrt(a, b)` fall back to an ordinary call `Row`.
- Multiplication uses the middle dot `U+00B7`; subtraction and unary minus use
  the typographic minus `U+2212` in the box tree. The legacy `to_text` renderer
  keeps ASCII `-` and wraps every binary expression in parentheses.
- The current core AST has no matrix or subscript expression. `layout` never
  emits `Matrix` or `Subscript`; both nodes are public and can be built with
  `layout_matrix` and `layout_subscript`. Adding AST support later only requires
  routing those expressions to the existing helpers.
- Expressions nested deeper than `MAX_LAYOUT_DEPTH` (256) are replaced by a
  `Text("…")` box instead of recursing without bound.

## Precedence and parenthesization

Precedence levels, lowest to highest:

| Construct                         | Level |
|-----------------------------------|-------|
| `+`, `-`                          | 1     |
| `*`, `/`                          | 2     |
| unary `-`, `!` (`Not`)            | 3     |
| `^`                               | 4     |
| numbers, identifiers, calls       | 5     |

Parentheses are inserted as `Row([Text("("), child, Text(")")])` with zero gap:

- **Add/Sub/Mul rows** parenthesize an operand when its precedence is lower than
  the parent's. In addition:
  - a right-hand unary negation is parenthesized (`a − (−b)`, `a · (−b)`); a
    left-hand negation is not (`−a · b`);
  - the right operand of subtraction is parenthesized when it is an `Add` or
    `Sub` expression (`a − (b + c)`), while a left operand needs no parentheses
    (`a + b − c`). `Add` with a right-hand `Sub` also stays unparenthesized.
- **Multiplication** with a left or right `Add`/`Sub` operand parenthesizes it
  (`(a + b) · c`, `a · (b + c)`).
- **Power base**: only an atom-level expression (number, identifier or call)
  needs no parentheses. Negations, nested powers and binary expressions are
  parenthesized: `(−x)^2`, `(a^b)^c`, `(a + b)^2`, and fractions as bases become
  `(a/b)^2` in the tree (a `Row` wrapping the `Fraction`). The exponent is
  structurally grouped by the raised script box, so no literal parentheses are
  added around the exponent.
- **Unary minus** parenthesizes its operand when the operand is a non-power
  binary expression or another negation: `−x^2` stays unparenthesized because
  `Pow` binds tighter than unary minus, while `−(a + b)`, `−(a · b)` and
  `−(−x)` are wrapped.
- **Fractions** use the bar as the grouping construct: numerator and denominator
  are laid out without literal parentheses (`(a + b) / c` becomes a `Fraction`
  whose numerator is the `a + b` row). Scripts and radicals similarly group
  their operands structurally.

## Geometry formulas

Let `fs = style.font_size` (sanitized non-negative) and `em(r) = fs * r`.
Every composite box takes its children already laid out and never mutates them.

### `Text`

Metrics come from the shaper. With `DeterministicShaper` and a run of `n`
characters at size `s`: `width = 0.6 * s * n`, `height = s`,
`baseline = 0.8 * s`.

### `Row`

Given `n` children with metrics `(w_i, h_i, b_i)` and gap `g`:

- `width = sum(w_i) + g * (n - 1)` (zero for an empty row);
- `ascent = max(b_i)`, `descent = max(h_i - b_i)`;
- `height = ascent + descent`, `baseline = ascent`.

An empty row has zero metrics. Children share a common baseline at `ascent`
from the row's top edge.

### `Fraction`

With numerator metrics `(nw, nh, nb)` and denominator `(dw, dh, db)`:

- `gap = em(fraction_gap)`, `rule = em(fraction_rule_thickness)`,
  `padding = em(fraction_padding)`;
- `width = max(nw, dw) + 2 * padding`;
- `baseline = nh + gap + rule / 2 + em(0.25)`, clamped to the height: the bar
  sits on the math axis, level with `=` and `+`;
- `height = nh + gap + rule + gap + dh`.

### `Superscript`

With base `(bw, bh, bb)`, script `(sw, sh, sb)` and
`shift = max(em(script_shift), bb - em(0.5))`, which keeps the script at the top
corner of a tall base:

- `width = bw + sw`;
- `ascent = max(bb, shift + sb)`;
- `descent = max(bh - bb, (sh - sb) - shift, 0)`;
- `height = ascent + descent`, `baseline = ascent`.

The script baseline is `shift` above the base baseline. `layout` lays the script
out with `font_size` multiplied by `script_scale`; `layout_superscript` expects
already-sized child boxes and only computes placement.

### `Subscript`

With the same base/script metrics and
`shift = max(em(subscript_shift), bh - bb - em(0.1))`:

- `width = bw + sw`;
- `ascent = max(bb, sb - shift, 0)`;
- `descent = max(bh - bb, shift + (sh - sb), 0)`;
- `height = ascent + descent`, `baseline = ascent`.

The script baseline is `shift` below the base baseline.

### `Radical`

With radicand `(rw, rh, rb)`, optional index `(iw, ih)`,
`rule = em(radical_rule_thickness)`, `clearance = em(radical_clearance)`,
`gap = em(radical_gap)`, nominal sign `em(radical_sign_width)`:

- reserved sign width = `max(nominal_sign, iw + 0.05 * fs)` when an index is
  present, otherwise `nominal_sign`;
- `radicand_top = rule + clearance`;
- `top_extra = max(0, ih - radicand_top)` when an index is present, else `0`;
- `width = sign_width + gap + rw`;
- `baseline = radicand_top + rb + top_extra`;
- `height = radicand_top + rh + top_extra`.

The index is laid out by the caller (typically at script scale); if it is taller
than the overbar clearance, the radicand is shifted down so no part exceeds the
top edge.

### `Matrix`

`layout_matrix(rows, style)` accepts already laid-out cells; rows may be jagged
and missing cells count as zero-sized:

- `columns = max(row.len())`; `column_gap = em(matrix_column_gap)`,
  `row_gap = em(matrix_row_gap)`;
- each `column_widths[j]` is the maximum cell width in column `j`;
- each row uses `ascent = max(cell.baseline)`, `descent = max(cell.height -
  cell.baseline)`, `row_heights[i] = ascent + descent`,
  `row_baselines[i] = ascent`;
- `width = sum(column_widths) + column_gap * (columns - 1)`;
- `height = sum(row_heights) + row_gap * (rows - 1)`;
- `baseline = height / 2 + mean(row_baselines[i] - row_heights[i] / 2)`, which
  centres the grid on the math axis; a single row keeps its own baseline.

An empty matrix, or a matrix whose rows are all empty, produces zero metrics,
no column widths and no row heights.

## Plain-text fallback

`to_text(expr: &Expr) -> String` remains source-compatible with the original
linear renderer used by the CLI. It does not use `LayoutStyle` or geometry:

- numbers/identifiers use their natural text;
- unary minus is `-`;
- calls are `name(arg1, arg2)`;
- binary expressions are always `(lhs op rhs)` with ` + `, ` - `, `·`, `/` or
  `^` as the operator text.

## Testing

`crates/mathcrab-render/tests/layout.rs` covers `to_text`, text metrics and font
size scaling, fractions, powers, subscripts, radicals (with and without index),
precedence parenthesization, nested calls, matrices (including jagged and empty
grids), invalid style values, the recursion bound, custom shaper metrics and
metric invariants. All assertions are pure floating-point geometry and require
no fonts or GUI backends.
