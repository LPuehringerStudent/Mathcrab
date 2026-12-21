# RFC 0002: Native worksheet file format (`.mcrab`)

- **Status:** accepted
- **Author:** rfc2-agent
- **Created:** 2026-12-16
- **Decided:** 2026-12-21
- **Issue:** [#8](https://github.com/LPuehringerStudent/Mathcrab/issues/8); decision review [#21](https://github.com/LPuehringerStudent/Mathcrab/issues/21)
- **Affects:** `crates/mathcrab-document`, future `.mcrab` save/load implementation, CLI import/export, GUI open/save, docs

## Context

Mathcrab currently has a small in-memory worksheet model in `crates/mathcrab-document`
(`Worksheet`, `Region`, `Position`, `RegionKind::{Math, Text}`) built on the
`mathcrab-core` AST (`Statement::{Define, Evaluate}` and `Expr::{Number, Ident, Neg,
Binary}`). There is no native on-disk format yet. The only planned interchange path is
WP-03's **read-only** `.mcdx` importer, which parses a proprietary ZIP/XML archive into
this document model. `.mcdx` is an import source, not a format Mathcrab owns or writes.

We need an open, versioned, diff-friendly worksheet format that:

- can represent every current document field without loss, and can grow to cover
  pages, region sizes, plots, solve blocks, images/embeds, units/display settings and
  provenance metadata without a redesign;
- is human-readable and reviewable in git diffs;
- survives parallel work packages and future upgrades with an explicit compatibility
  and migration policy;
- contains no proprietary assets, no opaque binary payloads, and no dependency on
  Mathcad's XML schema.

This RFC decides the file container, encoding, syntax, schema/versioning policy,
document-model mapping, validation/round-trip contract, and the `.mcdx` boundary.
Implementation is explicitly out of scope here and will be a future work package
(WP-12+ in `docs/plan.md`).

## Goals / non-goals

### Goals

- Define a single-file, plain-text, UTF-8 `.mcrab` format using JSON.
- Map every field of the current `mathcrab-document` model and the `mathcrab-core` AST
  to an explicit, tagged, schema-validated representation.
- Specify reserved extension points for future region kinds (plots, solve blocks,
  images/embedded objects) and document-level settings/metadata.
- Guarantee deterministic canonical serialization and lossless semantic round-trips
  for all valid documents.
- Define fail-closed validation, version handling, forward/backward behavior and a
  migration path.
- Keep a clean boundary with `.mcdx` read-only import (WP-03).
- Provide a concrete v0 example and a test matrix for the future implementation.

### Non-goals

- Implementing the serializer/parser or changing `crates/mathcrab-document` code now.
- Writing or exporting `.mcdx` files, or matching Mathcad's XML schema.
- Defining the exact schema of future plot/solve/image objects beyond reserved tags and
  extension rules.
- Defining the full value/numeric model (owned by RFC 0001 / WP-05); this RFC defines
  how the AST literals that exist today are written and how later AST additions extend
  the schema.
- Supporting embedded binary images or arbitrary binary blobs in v0.

## Proposal

### 1. File shape, container and encoding

**Decision:** a `.mcrab` worksheet is exactly **one plain-text JSON document**, UTF-8
encoded, no ZIP container, no companion archive, no directory required for v0.

- Extension: `.mcrab` (lowercase). A worksheet is one file; no sidecar is required for
  v0 documents.
- Encoding: UTF-8, no byte-order mark on write. Invalid UTF-8 is a load error. A UTF-8
  BOM (`EF BB BF`) is rejected as a format error so the canonical bytes have one
  representation.
- Line endings: readers accept LF or CRLF; canonical writers emit LF only.
- Trailing newline: canonical output ends with exactly one `\n`.
- MIME type (for future CLI/desktop registration): `application/vnd.mathcrab.worksheet+json`;
  `application/json` is also acceptable when registering with tools that reject vendor
  types.
- JSON is strict JSON (RFC 8259): no comments, no trailing commas, no `NaN`/`Infinity`,
  no duplicate object keys. The top-level value is a JSON object.
- The format version is carried in the document itself (`format` + `version`), not in
  the file extension or filename.

Why a single plain file rather than a ZIP/OPC container: ZIP hides structure from
`git diff`, needs deterministic archive metadata to avoid binary churn, and encourages
opaque embedded blobs. Mathcrab's own format should be reviewable text. If a future
feature genuinely needs external assets (e.g. an image file), that is a separate
follow-up RFC; v0 deliberately forbids binary blobs. A future container (if ever
needed) must be a new version/major decision, not an implicit ZIP wrapper around v0.

### 2. Syntax choice: JSON over plain custom text, TOML or RON

**Decision:** **JSON** with a canonical pretty-printed style.

Rationale:

- The document is a tree of heterogeneous tagged objects (regions with math AST or
  text, pages, settings). JSON represents tagged unions naturally using an explicit
  `"kind"` discriminator, and arrays of regions/AST nodes stay readable when
  pretty-printed.
- `serde` + `serde_json` are the standard Rust tooling, deterministic enough with a
  canonical writer, and produce `f32`/`f64` numbers that round-trip through short
  decimal formatting. External editors, linters and future scripts can read JSON
  without a Mathcrab-specific parser.
- JSON has a single well-defined string escaping model, so arbitrary text regions and
  AST identifiers round-trip exactly.
- Strict JSON validation is simple and fail-closed; there is no grammar to extend or
  accidentally diverge from.

Alternatives considered:

- **TOML:** pleasant for flat configuration, but heterogeneous region objects and
  nested ASTs become awkward (`[[regions]]` with inline tables, no null, mixed arrays
  are tables/arrays of tables). The AST would be noisy and hard to diff. Better for
  future user config files, not worksheet trees.
- **RON:** maps Rust enums directly (`Math(Define { .. })`) and has a nice Rust-native
  feel, but has fewer external tools, a less standardized grammar and weaker
  cross-language interoperability. Explicit `"kind"` tags in JSON give the same
  tagged-union clarity with a stable, widely supported syntax.
- **Plain custom text syntax:** could look closest to Mathcad formulas, but would
  require a second parser, escaping rules, a layout/text encoding, and schema
  evolution machinery. The math expression syntax is already a **statement string**
  concept for editing/CLI; the file format should store the structured AST, not
  re-parse a proprietary or ad-hoc worksheet layout language.
- **JSON Lines / multiple files:** complicates atomic save, validation and version
  handling. One JSON object is simpler and still diff-friendly when formatted for
  regions.

### 3. Diff-friendliness contract

The canonical writer must produce deterministic output suitable for git review:

1. Two-space indentation; each object/array element is broken across lines except
   empty arrays/objects (`[]`, `{}`).
2. Fixed key order per object, matching this RFC (top-level: `format`, `version`,
   `title`, `pages`, `regions`, `settings`, `metadata`; region: `id`, `page`,
   `position`, `size` when present, `kind`, then kind payload; AST: `kind`, then
   fields). This avoids map-order churn from hash maps.
3. Regions are written sorted by ascending `id`. The model may keep insertion order
   for `regions()`, but canonical persistence uses ID order so moving/editing a region
   does not renumber or reshuffle unrelated blocks. Duplicate IDs are invalid.
4. `pages` is written in ascending page index; page size objects use fixed key order.
5. `metadata` keys are sorted lexicographically by key; nested metadata values use
   sorted object keys recursively. No volatile fields (timestamps, hostnames, process
   IDs, random UUIDs) are added automatically. Provenance is only written when the
   caller/import process explicitly supplies it.
6. Numbers: finite JSON numbers only. The canonical writer emits the shortest decimal
   representation that round-trips to the same `f32`/`f64` value (standard
   `serde_json`/`ryu` behavior). `NaN`, infinities and values that overflow the target
   type are validation/load errors, never silently coerced.
7. Strings are JSON-escaped minimally; UTF-8 text content is kept as readable Unicode
   (`"café"`, not `\u00e9`) except where JSON requires escaping (`"` `\` and control
   characters). Text regions keep exact content, including embedded `\n`; canonical
   output does not trim or normalize text.
8. Empty optional fields: `metadata` is omitted when empty, `size` is omitted when
   absent, and optional future fields are omitted when absent. V0 settings fields are
   resolved and always emitted with their effective values so a file states its own
   behavior explicitly.

These rules make `serialize(parse(bytes)) == bytes` for canonical files and make
typical diffs touch only the changed region/field.

### 4. Versioning, compatibility and migrations

Top-level header fields:

```json
"format": "mathcrab.worksheet",
"version": 0
```

- `format` is a fixed literal `"mathcrab.worksheet"`. A different/missing `format` is
  an error (`UnsupportedFormat`), not a guess based on extension.
- `version` is a non-negative integer schema revision. This RFC defines **version 0**.
  It is an integer rather than semver so migration dispatch is unambiguous.
- **Backward compatibility:** a reader that supports versions `0..=N` can open any
  file in that range; when a new version is introduced, an explicit migration converts
  older versions to the current in-memory model. The writer always emits the highest
  version it supports (v0 today).
- **Forward behavior:** a file with `version > N` (or a non-integer/negative version)
  fails with `UnsupportedVersion { found, max_supported }`. The reader must not open
  it partially, silently drop data, or resave it as a lower version.
- **Additive schema changes:** because v0 readers reject unknown fields, adding a field
  requires a version bump (or an explicit policy decision in a future RFC). New readers
  must continue to load old files via migration/defaults. This favors fail-closed
  correctness over guessing whether an unknown field is safe to drop.
- **Unknown fields:** in v0, unknown properties on any known object are **errors**,
  not ignored. In particular, loading a v0 file with a misspelled field must fail with
  a path-qualified diagnostic (e.g. `regions[2].position.x`) rather than silently
  losing it on save. Producers that need private annotations should use the typed
  `metadata` map (which is preserved), not invent ad-hoc fields.
- **Unknown region kinds / AST node kinds:** in v0 these are errors. A v0 document may
  only contain `"math"` and `"text"` regions and the AST nodes listed in section 6.
  Future plot/solve/image kinds must be introduced by a version bump/extension RFC;
  older readers must refuse to open them rather than render an empty placeholder or
  overwrite them.
- **Migration policy:** migrations are pure functions `vN -> vN+1` over validated JSON
  or the typed pre-migration model, run in order, then the result is validated against
  the current schema. Migrations must be deterministic, must not invent region IDs,
  and must preserve unchanged text/positions/metadata. Each migration has fixture tests:
  a checked-in vN file loads under the current reader and produces the expected model
  and canonical vN+1 output. A file already at the current version skips migrations.
- **Validation before mutation:** format, version and schema validation run before a
  document replaces an open file or is considered loaded. Errors carry a machine-readable
  code (`Io`, `InvalidUtf8`, `BomRejected`, `InvalidJson`, `UnsupportedFormat`,
  `UnsupportedVersion`, `Validation { path, message }`, `UnsupportedFeature`) and a
  human-readable path/message.
- **No downgrade export in v0:** saving always writes the current version. A future
  implementation may add explicit "save for older version" only if a follow-up RFC
  defines lossy/blocked fields; absent that, it must refuse to write a version it cannot
  faithfully represent.

### 5. Top-level document schema (v0)

Conceptual shape (all keys shown; optional keys noted):

```json
{
  "format": "mathcrab.worksheet",
  "version": 0,
  "title": "Beam deflection check",
  "pages": [
    { "width": 612.0, "height": 792.0 }
  ],
  "regions": [
    {
      "id": 0,
      "page": 0,
      "position": { "x": 72.0, "y": 72.0 },
      "size": { "width": 240.0, "height": 28.0 },
      "kind": "math",
      "statement": {
        "kind": "define",
        "name": "L",
        "expr": { "kind": "number", "value": 4.0 }
      }
    },
    {
      "id": 1,
      "page": 0,
      "position": { "x": 72.0, "y": 116.0 },
      "kind": "math",
      "statement": {
        "kind": "evaluate",
        "expr": {
          "kind": "binary",
          "op": "mul",
          "lhs": { "kind": "ident", "name": "L" },
          "rhs": { "kind": "ident", "name": "m" }
        }
      }
    },
    {
      "id": 2,
      "page": 0,
      "position": { "x": 72.0, "y": 164.0 },
      "size": { "width": 360.0, "height": 48.0 },
      "kind": "text",
      "text": "Beam length in metres.\nEdit values above; results recalculate in reading order."
    }
  ],
  "settings": {
    "unit_system": "si",
    "show_units": true,
    "precision": 4
  },
  "metadata": {
    "author": "example",
    "description": "Synthetic v0 example for the format test suite"
  }
}
```

Top-level fields:

| Field | Type | Required | Mapping / rules |
|---|---|---|---|
| `format` | string | yes | Must equal `"mathcrab.worksheet"`. |
| `version` | integer | yes | Schema revision; `0` in this RFC. |
| `title` | string | yes | `Worksheet::title`; may be empty; UTF-8; no trimming/normalization on load/save. |
| `pages` | array of page objects | yes | At least 1 page; v0 documents always carry at least the default page; array index is the page number. Page object: `width` and `height` (finite positive numbers in points, measured top-left origin, y downward). Recommended default constants for new worksheets: `DEFAULT_PAGE_WIDTH_PT = 612.0`, `DEFAULT_PAGE_HEIGHT_PT = 792.0`. |
| `regions` | array of region objects | yes | May be empty. Unique `id`s; canonical output sorted by `id`. |
| `settings` | object | yes | Always resolved/emitted (see section 8). |
| `metadata` | object | no | Free-form provenance/annotation map; preserved; keys strings, values JSON scalars/arrays/objects; omitted when empty; canonical keys sorted. |

Notes on mapping to the current model:

- The current `Worksheet` has only `title` and a flat `regions: Vec<Region>` plus
  private `next_id`. The future format implementation will serialize `title`, `pages`
  (default page when the model has none), and `regions`. `next_id` is **not stored**;
  on load it is recomputed as `max(region.id) + 1`, or `0` for an empty worksheet. This
  avoids a redundant counter that can drift from the IDs and keeps diffs clean.
- `page` defaults to `0` if omitted on region input? **No:** v0 schema requires `page`
  explicitly on every region (even when 0) so the field is unambiguous; readers do not
  guess. The in-memory model can default to page 0 before serialization, and canonical
  writers always emit it.
- `size` is optional in v0 because the current `Region` struct has no size. When
  present it is `{ "width": finite > 0, "height": finite > 0 }` in points; absent means
  "intrinsic/unset size" in the model. Future layout/render work can populate it without
  changing positions or IDs.
- `pages` entry objects currently have no `id`, just geometry; page identity is its
  index. Future page-level metadata requires a versioned extension.

### 6. Region kinds and AST mapping

Every region object has common fields:

- `id`: non-negative integer, unique across the whole worksheet (not just per page).
  Must fit `u64`; IDs are stable and never renumbered on load/save.
- `page`: zero-based integer index into `pages`; must be `< pages.len()`.
- `position`: `{ "x": number, "y": number }` in points from the page's top-left;
  finite `f32` values. This maps directly to `Position`.
- `size`: optional `{ "width": number, "height": number }` in points; finite positive
  `f32` values when present.
- `kind`: discriminant string. V0 values: `"math"`, `"text"`. Any other value is a
  validation error in v0.

**Math region** (`"kind": "math"`) has a required `statement` object mapping directly
to `mathcrab_core::Statement`:

```json
{
  "kind": "define",
  "name": "F",
  "expr": {
    "kind": "binary",
    "op": "mul",
    "lhs": { "kind": "number", "value": 3.0 },
    "rhs": { "kind": "ident", "name": "kg" }
  }
}
```

Statement kinds:

- `{ "kind": "define", "name": "<identifier>", "expr": <expr> }` maps to
  `Statement::Define { name, expr }`.
- `{ "kind": "evaluate", "expr": <expr> }` maps to `Statement::Evaluate(expr)`.

Expression node kinds (all tagged with `"kind"`):

| JSON node | Rust AST | Validation |
|---|---|---|
| `{ "kind": "number", "value": <finite JSON number> }` | `Expr::Number(f64)` | Must be finite; parsed as `f64`. `-0.0` and `0.0` are semantic equals, canonical writer emits `0.0` for zero. Non-finite/overflow is rejected. |
| `{ "kind": "ident", "name": "<string>" }` | `Expr::Ident(String)` | Must match the parser's identifier grammar: ASCII letter or `_` followed by ASCII alphanumerics or `_`; non-empty; no whitespace/operators. Unknown identifiers are allowed at the format layer (semantic/evaluation errors belong to the evaluator, not the file parser). |
| `{ "kind": "neg", "expr": <expr> }` | `Expr::Neg(Box<Expr>)` | Exactly one required child. |
| `{ "kind": "binary", "op": "<op>", "lhs": <expr>, "rhs": <expr> }` | `Expr::Binary { op, lhs, rhs }` | `op` is one of `"add"`, `"sub"`, `"mul"`, `"div"`, `"pow"` mapping to `BinOp::{Add, Sub, Mul, Div, Pow}`. Both children required. |

No implicit-multiplication node exists in the AST; it is resolved by the parser into
`mul` nodes. Format serialization always writes the AST, not the original source text,
so parsing is not required to load a worksheet and ASTs built directly by the GUI are
losslessly saved.

AST nesting depth is bounded on load (recommended `MAX_AST_DEPTH = 1024`) to avoid
stack exhaustion on hostile/corrupt files; exceeding it is a `Validation` error.

**Text region** (`"kind": "text"`) has a required `text` string mapping directly to
`RegionKind::Text(String)`. The string is arbitrary valid UTF-8 (JSON escapes decoded
by the JSON parser), may be empty, and is preserved exactly: no trimming, no line-ending
rewrite, no Markdown/HTML interpretation in v0. A rendered rich-text model can be added
later as a new tag/version.

### 7. Future object kinds (plots, solve blocks, images/embedded objects)

V0 cannot represent these; implementing them requires extending `RegionKind` and
bumping the format version (or adding a documented optional payload schema). The
format reserves the following conceptual tags so future work does not collide:

- `"kind": "plot"`: future payload would reference data series expressions or region
  IDs, axis ranges/units and style; no binary plot images. No v0 file may contain it.
- `"kind": "solve_block"`: future payload would contain constraints/equations, guess
  values, units and result placement/binding; v0 rejects it.
- `"kind": "image"`: future embedded object. V0 explicitly permits **no image data and
  no base64/binary blobs**. If images are added later, a follow-up RFC must choose
  between (a) a sidecar asset file referenced by relative path plus SHA-256 and
  dimensions, or (b) an explicitly capped inline encoding. The RFC should not smuggle
  binaries into `metadata`.
- `"kind": "container"` / grouped regions: not defined; future version.

Future extension rules: add a new `kind` string, document required fields, add
validation, add migration or version bump per section 4, and ensure old readers fail
closed with `Validation`/`UnsupportedFeature` instead of dropping regions. A
`features` list is not needed in v0 because unknown kinds/fields already fail closed;
a future version can add it if partial-reading becomes a requirement.

### 8. Settings and metadata

`settings` maps worksheet-wide presentation/evaluation-neutral settings. V0 fields and
defaults:

| Field | Type | Default | Meaning |
|---|---|---|---|
| `unit_system` | `"si"` \| `"us"` \| `"cgs"` | `"si"` | Preferred display unit system. Stored values are always SI base quantities (per `mathcrab-units`); this affects presentation/conversion only, not evaluation. |
| `show_units` | boolean | `true` | Whether results display their units. |
| `precision` | integer `1..=15` | `4` | Number of significant digits used when displaying numeric results. Out-of-range values are validation errors; v0 does not define separate decimal-place vs significant-digit modes. |

All three keys are required in canonical v0 output; a loader may accept missing keys as
defaults only within v0's documented optional-input policy? To keep v0 strict, the
schema requires all three keys (the writer always emits them); missing keys are
validation errors. Future settings (e.g. per-quantity unit overrides, angle unit,
rounding mode, recalculation mode) are additive and require a version bump/extension
under the policy above. Unknown keys are errors.

`metadata` is an optional JSON object for provenance and annotations, preserved
verbatim semantically. Recommended conventions (not schema-enforced in v0):

- `"author"`, `"description"`, `"created_with"` (software name/version),
  `"source"` (e.g. an object describing `.mcdx` import: file name, importer version,
  import timestamp chosen by the caller, warnings list).
- Values are any valid JSON value, but must not contain binary blobs or huge embedded
  data (size limits below).
- The writer must not synthesize volatile metadata automatically; callers that want a
  timestamp pass one explicitly, accepting diff churn. On save, existing metadata is
  preserved unless the caller edits it.
- Keys are sorted in canonical output; duplicate JSON keys are invalid.

### 9. Validation rules and limits

The format loader is the trust boundary and must validate **before** constructing or
returning a `Worksheet`, failing closed with no partial document. Checks:

1. Input bytes are valid UTF-8 without BOM; file size ≤ `MAX_FILE_BYTES = 32 MiB`
   (recommended; readable error if exceeded) and JSON recursion depth ≤
   `MAX_JSON_DEPTH = 128`.
2. Strict JSON: one top-level object, no trailing non-whitespace bytes, no duplicate
   keys, no comments. Invalid JSON is rejected as `InvalidJson`.
3. `format == "mathcrab.worksheet"`; `version` is a supported non-negative integer.
4. Top-level fields are exactly the known set (plus optional `metadata`); unknown keys
   rejected with a path in the message.
5. `pages` is non-empty; every page has finite positive `width`/`height` (reasonable
   upper bound e.g. ≤ 1_000_000 pt to catch corruption); `regions` is an array (may be
   empty) with ≤ `MAX_REGIONS = 100_000` entries.
6. Every region: required keys present, no unknown keys; `id` fits `u64` and is unique;
   `page` in range; `position` has finite `x`/`y`; optional `size` has finite positive
   `width`/`height`; `kind` is `"math"` or `"text"` in v0.
7. Math `statement` matches the tagged schema exactly (required/allowed keys, valid
   identifiers, valid `op`, finite numbers, bounded AST depth); text `text` is a string.
8. Settings fields have correct types/ranges; metadata is a JSON object with string
   keys and bounded total serialized size (`MAX_METADATA_BYTES = 1 MiB` recommended).
9. Semantic checks that belong to document model, not format: duplicate IDs, page
   range, identifier syntax, size positivity, and schema shape. Evaluation errors
   (undefined identifier, bad units) are **not** load errors; they remain evaluator
   results so a worksheet with a temporarily broken formula still opens.

Reading order is not stored; it is derived from geometry exactly as
`Worksheet::in_reading_order` does today: sort by `position.y` ascending, then
`position.x` ascending, preserving relative order for exact ties (stable sort). Page
order (if multiple pages) is page index first, then geometry. Do not persist a derived
order field that could disagree with coordinates.

### 10. Document-model mapping summary

| Model / future field | V0 format representation | Notes |
|---|---|---|
| `Worksheet.title` | top-level `title` | exact string |
| `Region.id` | region `id` | `u64`, unique, stable |
| `Region.pos` (`Position { x, y }` f32) | region `position.{x,y}` | points, top-left, finite |
| Future region size | region `size.{width,height}` | optional; absent when unset |
| Future page/geometry | top-level `pages[]` | regions reference by `page` index |
| `RegionKind::Math(Statement)` | region `kind: "math"` + `statement` | AST tagged JSON; full `Statement`/`Expr` mapping above |
| `RegionKind::Text(String)` | region `kind: "text"` + `text` | exact UTF-8 |
| Future plots/solve/images | reserved `kind` values | not valid in v0; versioned extension |
| Future settings (units/display/precision) | `settings.{unit_system,show_units,precision}` | defaults resolved and written |
| Future metadata/provenance | optional `metadata` object | preserved; no volatile auto-fields |
| `Worksheet.next_id` (private) | not stored | recomputed `max(id)+1` (0 if empty) on load |
| Reading order | not stored | derived by `y` then `x` stable sort |

Recommended future API (for the implementation WP, not implemented here): a
`mathcrab_document::format` module (or `worksheet_format`) exposing version constants,
`load_str`/`load_bytes`/`load_file`, `to_canonical_string`/`save_file`,
`validate`, and a typed `FormatError` enum. Serialization should use `serde`/
`serde_json` with explicit DTO structs and `#[serde(deny_unknown_fields)]`, or an
equivalent hand-written strict parser if dependency review prefers; whichever is
chosen, canonical ordering and error paths must match this RFC. `mathcrab-document`
already depends on `mathcrab-core`; adding `serde`/`serde_json` is a justified,
minimal dependency change for the implementation issue (not this docs WP).

### 11. Round-trip guarantees

For every valid v0 document `D`:

1. **Semantic round-trip:** `load(to_canonical_string(D)) == D` in the document model,
   including title, page geometry, every region ID/position/size/kind, exact text
   strings, AST structure and literal values, settings and metadata.
2. **Byte canonical stability:** for canonical bytes `B`,
   `to_canonical_string(load(B)) == B`. This covers LF endings, trailing newline, fixed
   key order, sorted IDs/metadata keys, number formatting and escaping.
3. **No hidden ID mutation:** loading and saving does not renumber regions, change
   `next_id` behavior for existing IDs, reorder stored regions relative to canonical
   rules, or inject timestamps/metadata.
4. **Lossless supported subset only:** if a file contains an unsupported version/kind/
   field, load fails; it never returns a truncated model that a subsequent save would
   silently corrupt. Callers must not overwrite a file they failed to load.
5. **Float fidelity:** finite `f32` positions/sizes and `f64` AST literals use
   round-trip-safe decimal formatting; `serde_json`'s shortest round-trip formatting is
   expected to preserve bits for finite values. Tests must assert equality (and, where
   relevant, `to_bits()`), including tricky literals like `0.1`, `1e-300`, large finite
   values, and `-0.0` normalization policy.

### 12. Relationship to `.mcdx` read-only import (WP-03)

- `.mcdx` is a third-party proprietary ZIP/XML worksheet archive. WP-03 implements a
  **read-only importer** for the supported math50 subset into `Worksheet` /
  `RegionKind::Math(Statement)` / text placeholders. Mathcrab does **not** write
  `.mcdx`, does not claim full Mathcad compatibility, and never copies proprietary
  assets or templates.
- The `.mcrab` format is Mathcrab's own open format. Importing `.mcdx` produces a
  `Worksheet` in memory; saving that worksheet as `.mcrab` is the export path. There is
  no `.mcdx` writer and no binary blobs in `.mcrab`: unsupported `.mcdx` nodes produce
  explicit import errors or documented placeholders, not raw embedded objects.
- Provenance from an import may be recorded in `.mcrab` `metadata.source` (e.g.
  `{ "kind": "mcdx", "importer": "mathcrab-document", "warnings": [...] }`) by the
  caller; it is optional, plain JSON, and must not include worksheet binary assets.
- Coordinates: WP-03 maps region `top`/`left` (and any size fields) into points used by
  `Position`/`pages`; the v0 `.mcrab` schema stores those points directly. Unit
  conversion and rounding are the importer's responsibility and should be documented
  with its fixtures.
- Error separation: `.mcdx` import errors (`McdxError`) and `.mcrab` format errors
  (`FormatError`) are distinct types; a failed import must not create a partial
  `.mcrab` save. The CLI can expose `import` (`.mcdx` → in-memory → `.mcrab`) and
  `check` (`.mcrab` validation) as future commands in WP-08/future format WP.
- No dependency from `mathcrab-document` format code to a ZIP/XML parser is needed for
  `.mcrab`; importer dependencies stay isolated behind the `mcdx` module.

### 13. Concrete v0 schema example

Minimal valid document (empty worksheet):

```json
{
  "format": "mathcrab.worksheet",
  "version": 0,
  "title": "",
  "pages": [
    { "width": 612.0, "height": 792.0 }
  ],
  "regions": [],
  "settings": {
    "unit_system": "si",
    "show_units": true,
    "precision": 4
  }
}
```

Complete example exercising every v0 AST node and optional field is in section 5; a
larger canonical fixture should include a `define` using unary negation and power:

```json
{
  "kind": "define",
  "name": "energy",
  "expr": {
    "kind": "binary",
    "op": "mul",
    "lhs": { "kind": "ident", "name": "m" },
    "rhs": {
      "kind": "binary",
      "op": "pow",
      "lhs": { "kind": "ident", "name": "c" },
      "rhs": { "kind": "number", "value": 2.0 }
    }
  }
}
```

and an evaluate with subtraction/division and negation:

```json
{
  "kind": "evaluate",
  "expr": {
    "kind": "binary",
    "op": "div",
    "lhs": { "kind": "neg", "expr": { "kind": "binary", "op": "sub", "lhs": { "kind": "number", "value": 1.0 }, "rhs": { "kind": "number", "value": 0.5 } } },
    "rhs": { "kind": "number", "value": 2.0 }
  }
}
```

### 14. Test plan for the future implementation

Unit/integration tests in `mathcrab-document` (synthetic fixtures only, no `.mcdx`
proprietary assets):

1. **Minimal round-trip:** load minimal v0 example, assert title/pages/empty regions/
   defaults; serialize and assert exact canonical bytes; reload and compare model.
2. **Full v0 round-trip:** fixture containing math/text regions, all AST nodes
   (`number`, `ident`, `neg`, `binary` for all five ops), `define` and `evaluate`,
   Unicode text with quotes/backslashes/newlines/CRLF inside text, optional `size`,
   multiple pages, custom settings, nested metadata; assert semantic equality and
   canonical bytes.
3. **Canonical stability / determinism:** `serialize(load(serialize(doc))) ==
   serialize(doc)`; construct regions in non-ID order and metadata/hash-map-like input
   and assert sorted IDs/keys; assert exactly one trailing LF; no BOM; LF only.
4. **ID handling:** duplicate region IDs rejected; `next_id` recomputed from max ID
   (including sparse IDs); empty worksheet starts at 0; saving does not renumber.
5. **Reading order:** positions with ties test stable order/insertion tie behavior and
   y-then-x ordering; reading order is not stored and changes when positions change.
6. **Header/version errors:** missing/wrong `format`; missing/negative/string/fractional
   `version`; `version: 1` and `version: 999` rejected with `UnsupportedVersion`;
   trailing bytes after JSON rejected.
7. **Unknown-field handling:** unknown top-level key, unknown region key, unknown
   `kind`, unknown AST node/op, unknown settings key — each gives path-qualified error;
   metadata unknown keys are allowed because metadata is a free map.
8. **Malformed input:** invalid UTF-8, BOM, bad JSON, duplicate JSON keys, wrong types,
   `NaN`/`Infinity`/overflow numbers, non-finite impossible via JSON but `1e999`
   rejected, negative/zero page dimensions, out-of-range page index, negative-
   positioned? (positions may be negative if off-page; decide: allowed as finite f32;
   document tests), non-positive `size`, out-of-range precision, overly long/deep AST
   and too-large metadata/file.
9. **String/number fidelity:** exact text including control escapes, emoji/non-ASCII;
   f64 literals `0.1`, `1e-300`, `1.7976931348623157e308`, subnormals; f32 positions
   bit/equality round-trip; `-0.0` canonical normalization.
10. **Failure atomicity:** a failed load leaves existing worksheet unchanged; no
    partial state; errors implement `Display`/`Error` and carry stable codes.
11. **Migration harness (future-proofing):** fixed v0 fixtures + tests that version
    dispatch calls migrations in order; a dummy v0→v1 test migration pattern documented
    so the first real bump has a template; current reader always loads v0 fixture.
12. **`.mcdx` boundary:** synthetic archive imported to model, saved as `.mcrab`,
    reloaded equal; unsupported node import returns error and writes no `.mcrab`; no
    binary bytes in output; metadata.source preserved if caller sets it.
13. **Property/fuzz tests:** arbitrary valid models round-trip through canonical
    JSON; malformed byte strings never panic (return error); bounded parse resources.
14. **CLI (when added):** `check` exit codes for valid/invalid `.mcrab`; `import`
    writes canonical `.mcrab` and rejects overwrite without explicit force; format
    command uses `<file>.mcrab` extension by default.

### 15. Alternatives considered (format-level summary)

| Option | Verdict | Why |
|---|---|---|
| Single plain JSON `.mcrab` | **Chosen** | Diff-friendly, tagged tree friendly, standard Rust/tooling, strict validation, no blobs |
| ZIP/OPC container (like `.mcdx`) | Rejected for v0 | Hides text from diffs, binary churn, encourages opaque assets; only revisit via future RFC if sidecar assets need bundling |
| TOML | Rejected | Weak fit for heterogeneous nested region/AST trees; no null; noisy inline tables |
| RON | Rejected | Rust-friendly but smaller ecosystem/stability/interoperability; JSON tags give equivalent clarity |
| Custom line-oriented text format | Rejected | Requires bespoke parser/escaping/schema; risks divergence from AST; statement text alone cannot encode layout/settings |
| Directory of files (one per region) | Rejected | Atomic saves and distribution awkward; unnecessary for worksheet sizes |
| Binary serialization (bincode/msgpack/CBOR) | Rejected | Not human-editable/diff-friendly, version/schema churn, harder review; could be a cache format later outside `.mcrab` |

## Compatibility, migration and impact

- **Current code:** no code changes in this WP. `mathcrab-document` continues with its
  current model. The future implementation WP will add serialization DTOs and
  validation without changing the public `Worksheet`/`Region`/`RegionKind` semantics
  beyond documented additions (`page`, optional `size`, settings/metadata as decided
  by that issue).
- **Crate dependency direction:** `mathcrab-document` already depends on
  `mathcrab-core`; format code stays in `mathcrab-document` and uses `mathcrab-core`
  AST/units types (and `serde`/`serde_json` if approved in the implementation PR).
  `mathcrab-core` does not depend on `mathcrab-document`, keeping the DAG acyclic.
- **Existing tests:** current reading-order test remains valid (derived behavior
  unchanged). New format tests are synthetic fixtures; no proprietary `.mcdx` or
  binary assets are committed.
- **`.mcdx` importer WP-03:** unaffected in API; import output can later be saved as
  `.mcrab` through the format module. Coordinate conversion stays in WP-03.
- **CLI/future GUI (WP-08/app):** open/save uses `.mcrab`; import remains explicit
  `.mcdx` read-only path. CLI formatting/exit codes are future issue scope.
- **Version 0 naming:** `version: 0` signals an unstable pre-1 schema; changes that
  would break readers still bump the integer (0→1) once v0 is implemented, following
  section 4. Once a v1 ships, v0 migration fixtures remain in the test suite.

## Open questions

1. **JSON vs TOML/RON for human editing:** recommend **JSON** as decided above;
   confirm no reviewer requires TOML config-style editing or RON enum syntax. Default:
   JSON canonical pretty print.
2. **Default page geometry and units:** recommend `612 × 792 pt` (US Letter) as a
   neutral default constant with points as the internal coordinate unit; A4
   (`595.28 × 841.89 pt`) is the alternative. Confirm in the implementation WP if the
   GUI/render WP has a different convention; the schema stores explicit sizes either
   way.
3. **Number literal encoding:** JSON numbers (`f64`) vs decimal strings for exactness.
   Recommend JSON numbers with finite-only validation for v0; if RFC 0001 introduces
   rationals/complex literals, the AST gets new tagged node kinds in a version bump
   (or an exact-string variant if precision needs exceed JSON `f64` round-trip). The
   `serde_json` shortest-round-trip behavior is sufficient for `f64` today.
4. **Unknown fields policy:** strict rejection in v0 vs ignore-and-preserve unknown
   fields. Recommend **strict rejection** with `metadata` as the supported free-form
   annotation map; revisit preserve-unknown in a future version if forward-tolerant
   editing becomes a requirement. This prevents silent data loss.
5. **Page model:** flat `regions` with `page` index + top-level `pages` array vs nested
   `pages[].regions`. Recommend **flat `regions` + `page` index** for v0 because it
   maps cleanly to the current flat `Worksheet.regions` and keeps region IDs global and
   diffs localized; nested pages can be a future versioned change if page-level
   ordering/metadata becomes complex.
6. **Settings scope:** global settings only in v0 vs per-region display overrides.
   Recommend global `unit_system`/`show_units`/`precision` now; per-quantity/unit
   overrides later as an additive versioned field after units/display work.
7. **Embedded images later:** sidecar asset with checksum vs capped inline encoding.
   Recommend **sidecar asset reference** in a future RFC rather than base64 blobs, to
   keep `.mcrab` diffable and free of binary payload expectations; v0 forbids images.
8. **Comments in files:** JSON does not allow comments. Recommend no comments in v0
   (use `metadata.description`/text regions); if comments become necessary, adopt a
   dedicated extension/version rather than non-standard JSON.
9. **Size/depth limits:** recommended defaults `MAX_FILE_BYTES = 32 MiB`,
   `MAX_REGIONS = 100_000`, `MAX_AST_DEPTH = 1024`, `MAX_METADATA_BYTES = 1 MiB`,
   `MAX_PAGE_DIMENSION_PT = 1_000_000`, precision `1..=15`. Confirm with implementation
   WP/CLI before freezing as constants; they are deliberately generous for real
   worksheets and strict enough to refuse corrupt input without hanging.

## Decision

Accepted on 2026-12-21 by @LPuehringerStudent in [#21](https://github.com/LPuehringerStudent/Mathcrab/issues/21), as written: a single-file UTF-8 JSON `.mcrab` document with canonical deterministic serialization, integer `version: 0`, fail-closed validation and unknown-field rejection, explicitly tagged AST/region kinds, synthetic fixtures, and `.mcdx` kept separate as read-only import with no binary assets. The recommended defaults are accepted: US Letter `612 × 792 pt`, strict rejection of unknown fields, flat regions with a page index, global settings only in v0, sidecar asset references for a future image feature, no comments, and the stated file/region/AST/metadata/dimension/precision limits. Implemented in the `.mcrab` work package and merged in `dff687c`.
