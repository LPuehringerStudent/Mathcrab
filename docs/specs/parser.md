# Parser Conformance Spec

- **Status:** Active
- **Area:** parser
- **Rust target:** `mathcrab-parser`
- **Authority:** RFC 0001, `crates/mathcrab-parser/src/lib.rs` grammar header,
  `tests/conformance.rs`, `tests/arrays_ranges.rs`, `tests/functions.rs`.

## Public API

```rust
pub fn parse_statement(src: &str) -> Result<Statement, ParseError>;
pub struct ParseError { pub pos: usize, pub message: String }
```

`ParseError` `Display` is `parse error at {pos}: {message}` with character
position (`chars` index, counted in Unicode scalar values).

## Grammar and precedence

From low to high precedence:

1. `statement`:
   - `ident ":=" expr` → `Statement::Define`
   - `ident "(" [param ("," param)*] ")" ":=" expr` →
     `Statement::DefineFunction`
   - `expr ["="]` → `Statement::Evaluate`
   - Must consume all tokens; trailing tokens/extra `=` are errors.
2. `||` logical OR (left-assoc); `&&` logical AND (left-assoc); comparison
   `==`, `!=`, `<`, `<=`, `>`, `>=`; range forms `a..b` and `a, next..b`
   (backtracking so call argument commas stay unambiguous); additive `+`/`-`;
   multiplicative `*`, `/`, and implicit multiplication; unary `-`, `!`;
   power `^` (right-associative, right operand may be unary); postfix indexing
   `target[index]` / `target[i, j]` chained left-to-right; atoms.
3. Implicit multiplication occurs before a number, identifier, or `(` when
   juxtaposed: `3 kg`, `2(3 + 4)`, `m s`, `3i m`, `2 f(3)`.
   An identifier directly followed by `(` is a call (not implicit
   multiplication); explicit `*` is required for multiplication by a
   parenthesized expression after a name.
   `in` after an operand is the inch (`1 in`, `12 in + 1 ft`). It is a keyword
   only directly after the variable of `for i in …` and `sum(…, i in …)`.
4. `-2 ^ 2` parses as `-(2 ^ 2)`; `2 ^ -2` is valid (`2 ^ (-2)`);
   `2 ^ 3 ^ 2` parses right-associatively.

## Lexical rules

- Whitespace is ignored between tokens. Parser parses one statement; blank
  lines/comments (`#`) are handled by the CLI.
- Numbers: decimal digits with optional decimal point (`.5` valid), optional
  scientific exponent (`2e3`, `1E-3`); malformed/overflowing literals
  (`1e999`, incomplete exponent) are parse errors. Signs are unary operators,
  not part of number literals.
- Identifiers: start with alphabetic char, `_`, `°`, `℃`, or `℉`; continue
  with alphanumeric, `_`, `°`, `℃`, or `℉`; Unicode alphabetic accepted. `¤` is
  a name character, and `∞` is one directly after `_` (`R_∞`).
  The dotted names of built-in constants are single identifiers spelled with `_`
  (`N.A` → `N_A`); any other dot after a name is still an error.
  Reserved keywords/operator spellings from `is_reserved_name` cannot be
  function/parameter names (`true`, `false`, `if`, operators/punctuation).
- Booleans: `true`/`false` → `Expr::Bool`.
- Strings: double-quoted with escapes `\n`, `\r`, `\t`, `\0`, `\\`, `\"`, and
  `\u{HEX}` producing one Unicode scalar; unknown escape/malformed `\u`/
  unterminated string are parse errors. Stored unescaped.
- Operators/punctuation: `+ - * / ^ ( ) , ; . .. := = == != < <= > >= && || ! [ ]`.
  Any other character is a parse error at its char position.
- Affine temperature literals: a number followed by an affine unit symbol
  (`°C`, `degC`, `℃`, `°F`, `degF`, `℉`) parses as `Expr::AffineQuantity { value, unit }`
  at atom level, so `2 * 20 °C` is multiplication of 2 by `(20 °C)`, not
  `(2 * 20) °C`. Unary minus folds into an affine literal in the parser
  (`-20 °C` → `AffineQuantity { value: -20.0, unit: "°C" }`) and evaluates/
  formats as `-20 °C`.
- `i`/`j` are ordinary identifiers; complex literal `3 + 4i` uses implicit
  multiplication and core constants.
- `°`/Unicode unit symbols (e.g. `Ω`, `µ`, `°C`, `℃`, `Δ°C`) lex correctly;
  Mathcad delta intervals (`Δ°C`, `Δ°F`), Rankine `R`, and Unicode degree
  aliases resolve as linear/affine units in core.

## Arrays, ranges, calls, functions

- Vectors: `[expr, expr, ...]` → `Expr::Vector`. Matrices:
  `[a, b; c, d]` → `Expr::Matrix { rows, cols, data }` row-major. A
  single row is written with a trailing separator, `[a, b;]`, because `[a, b]`
  is a (column) vector. Rows must
  have equal columns; ragged rows are parse errors at the detected position.
- Indexing: `v[i]`, `A[i, j]`; indices are expression args in source order;
  can chain (`values(r)[2]`). Empty/missing index or malformed brackets parse
  error.
- Ranges: `start..end`, `start, next..end`; precedence relative to additive/
  comparison per grammar. `sum(0, 2..10)` must parse as one range argument;
  `f(1, 2, 3)` as three arguments. Malformed ranges produce parse errors.
- Calls: `name()`, `name(a, b, ...)`; commas separate args; nested calls and
  calls in arrays/ranges/indexes work. A direct identifier + `(` is always a
  call.
- Function definitions: `f()` and `f(x, y)`; params must be valid non-reserved
  identifiers, unique (`f(x, x) := x` parse error with duplicate-parameter
  message); missing commas, missing `)` or malformed parameter lines parse
  error; non-identifier/expression before `:=` parse error.
- Strings/booleans in arrays and indexing; affine elements inside arrays.

## Error contract

Parse failures must return `Err(ParseError)` with a sensible char `pos` and
non-empty message; never panic. Categories: malformed number/string/escape,
unexpected character, missing operand, missing `)`/`]`, bad comma/separator,
duplicate/invalid/reserved parameter, malformed function signature, ragged
matrix row, trailing input, extra `=` in definition, empty statement input.
Valid inputs should parse deterministically and exact AST shapes can be
asserted structurally.

## Required test coverage (TP-04)

New `tests/conformance_extra.rs` (do not duplicate existing tests) must cover:

- Every precedence/associativity level including mixed unary/logical/
  comparison/range chains and implicit multiplication edge cases
  (`2(3+4)`, `3i m`, `m(s+1)` call-vs-multiply, `-2^2`, `2^-2`, unary chains,
  `!` precedence/interaction with comparisons/logical).
- Numeric/string escape edge cases: all escapes, Unicode scalar escapes,
  invalid/malformed escapes, unterminated strings, embedded NUL/controls,
  `.5`, scientific forms, overflow/underflow literal errors.
- Identifier/Unicode lexing: `°`, `Ω`, `µ`, Unicode letters/underscore,
  reserved names in params/functions, keyword-like identifiers.
- Matrix/vector/index/range AST shape assertions and malformed cases (empty
  `[]`, missing semicolons/commas, duplicate index commas, ragged rows,
  ranges as call args, nested ranges/matrices/index chains, empty index).
- Function definition/signature parsing: zero/multiple params, duplicate,
  reserved, non-identifier, missing/extra punctuation, trailing tokens,
  body with ranges/arrays/affine.
- Affine literal AST placement and `2 * 20 °C`, negative values, all four
  symbols, standalone affine identifier still parses as `Ident`.
- Error position/message checks on representative malformed inputs; fuzz-like
  loop over deterministic hostile strings (empty, whitespace, operator soup,
  deep nesting at bound) ensuring no panic and either valid AST or `ParseError`.
- Round-trip/consistency checks with `mathcrab-testkit` source writer or
  `to_text` where appropriate.
