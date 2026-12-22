# Math Typesetting and Layout Conformance Spec

- **Status:** Active
- **Area:** render
- **Rust target:** `mathcrab-render`
- **Authority:** `docs/typesetting.md` (normative geometry/precedence and AST
  mapping), RFC 0003, `crates/mathcrab-render/tests/layout.rs`,
  `crates/mathcrab-render/src/*`.

## Public contract

- Tools/fonts-independent: no GUI/font/shaping dependency, no `unsafe`.
- Public tree: `Box`/`LayoutBox`, `Text`, `Row`, `Fraction`, `Superscript`,
  `Subscript`, `Radical`, `Matrix`; geometry newtypes `Width`, `Height`,
  `Baseline`, `Metrics` in points (`f32`), origin top-left, `x` right, `y`
  down.
- Every layout box has finite, non-negative width/height/baseline with
  `baseline <= height`. Invalid style/shaper values sanitise to zero/clamped
  values and must never panic.
- `LayoutStyle` defaults per `docs/typesetting.md` (`font_size 12`, script
  scale 0.7, operator gap 0.25, fraction gap 0.15/padding 0.1/rule 0.06,
  script shifts 0.4/0.2, radical gap/clearance/sign/rule, matrix gaps
  0.8/0.4, italic identifiers true); `LayoutStyle::new`/`with_font_size`.
- `TextStyle` NORMAL/ITALIC and `Text { text, font_size, style, metrics,
  source: Option<Range<usize>> }` (current AST has no spans → `None`).
- `TextShaper` custom-metrics boundary + `DeterministicShaper`:
  - deterministic advance ratio 0.6 em, ascent 0.8 em, descent 0.2 em;
  - width = `chars * 0.6 * font_size` counting Unicode scalar values;
  - ascent/baseline = `0.8 * font_size`, descent = `0.2 * font_size`,
    height = `font_size`;
  - `layout_with_shaper` passes raw text, effective font size (including
    script scaling) and `TextStyle`; negative/non-finite shaper metrics clamp.
- Public layout APIs: `layout(&Expr, &LayoutStyle)`, `layout_with_shaper`,
  `layout_fraction`, `layout_superscript`, `layout_subscript`,
  `layout_radical`, `layout_matrix`; `to_text` for `Expr`/`Statement`.

## AST mapping and parenthesisation

- The structured mapping and precedence rules are **normatively defined in
  `docs/typesetting.md` §AST mapping / §Precedence and parenthesization**.
  Tests must cover:
  - `Number`/`Ident` text runs; identifiers italic according to style;
  - unary minus typographic `−` and grouping rules;
  - `Call { name, args }` row `name(arg1, arg2)` with upright name and comma
    runs; one-arg `sqrt(x)` becomes `Radical`; `sqrt()`/`sqrt(a,b)` stay calls;
  - binary `+`/`-`/`*` rows with `+`/`−`/`·`; division becomes `Fraction`;
    power becomes `Superscript`;
  - precedence-aware parenthesization table from docs, including right-hand
    unary negation, subtraction right operand Add/Sub, power bases (only
    atom-level unparenthesized), unary minus operand rules, fractions/scripts/
    radicals grouping structurally;
  - newer AST variants (Bool, String, AffineQuantity, Not, Compare, Logical,
    Vector, Matrix, Range, Index) must be handled without panic and use the
    documented fallback/linear-box mapping; matrix literals should route to
    `Matrix` layout where supported or documented fallback in `layout.rs`;
  - `to_text` legacy exact shape: binary expressions always parenthesized,
    `·` multiplication, ASCII `-`, calls `name(arg1, arg2)`, statements
    `name := expr`, `f(x, y) := expr`, evaluate expression; Bool/String/Affine/
    arrays/ranges/indexes rendered in their source-like linear form.

## Geometry invariants

- `Row`: width sum + gap*(n-1), zero for empty; ascent max baselines,
  descent max(height-baseline), height sum.
- `Fraction`: width max(num,den)+2*padding; baseline = num.height + gap +
  rule/2 + 0.25 em (bar on the math axis); height = num.height + gap + rule + gap + den.height.
- `Superscript`/`Subscript`: placement per docs; script baseline shifts up/down;
  no negative ascent/descent; height includes all content.
- `Radical`: sign width max(nominal, index width+0.05*fs); rule+clearance;
  top extra shifts radicand/baseline when index taller; width = sign+gap+rad;
  height includes top extra.
- `Matrix`: column widths max per column; jagged rows tolerated; missing cells
  zero-size; row heights/baselines from cell metrics; empty matrix/rows produce
  zero metrics/no column/row vectors; width/height include gaps; baseline =
  height/2 + mean row (baseline - height/2).
- Recursion bound: `MAX_LAYOUT_DEPTH = 256`; deeper expressions replaced by
  `Text("…")` box without stack overflow/panic.
- `layout` deterministic: same input/style → equal tree and metrics.
- Style scaling: scaling font size scales geometry uniformly (all metrics
  proportional for deterministic shaper), custom style ratios affect spacing;
  extreme/NaN/negative values never panic or produce invalid metrics.
- Source mapping: `Text.source` `None` currently; custom shapers don't supply
  glyph handles.

## Required test coverage (TP-05)

New `tests/conformance_extra.rs` must audit existing `tests/layout.rs` and add
missing checks:

1. Every `Expr` variant and nested/edge combination, including all newer
   variants and literals/arrays/ranges/index/affine, with deterministic
   metrics invariants and no panic; exhaustively assert mapping type
   (Row/Fraction/Superscript/Radical/Matrix/Text) where docs specify.
2. Precedence matrix in both directions: cases that must parenthesize and
   near-miss cases that must not, for every operator/unary/power/fraction/
   script/radical combination.
3. Geometry boundary checks for empty/nested rows, tall scripts, negative/
   tiny/large font sizes, jagged/empty matrices, radical with/without index,
   fractional font sizes, non-finite/negative custom shaper outputs.
4. Deep recursion just below/at/above `MAX_LAYOUT_DEPTH` including long
   right-nested powers/unary/binary chains; no stack overflow or invalid box.
5. Custom shaper call inspection: receives raw Unicode text, effective scaled
   font size, style; returns metrics used and sanitised; deterministic shaper
   exact formulas for multi-byte Unicode/empty text.
6. `to_text` exact expected strings for every Statement/Expr variant and
   round-trip/parseable linear output where applicable.
7. Determinism/properties: repeated layouts equal; scaling font size scales
   widths/heights/baselines by the same factor for deterministic shaper.
