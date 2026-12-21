# Worksheet Model and Document Formats Conformance Spec

- **Status:** Active
- **Area:** format/document
- **Rust target:** `mathcrab-document`
- **Authority:** RFC 0002, RFC 0001, `crates/mathcrab-document/src/lib.rs`,
  `src/mcrab.rs`, `src/mcdx.rs`, `tests/mcrab.rs`, `tests/mcdx.rs`.

## Worksheet model

- `Worksheet { title, pages, settings, metadata, ... }` owns positioned
  regions; `Worksheet::new(title)` / `Default` creates one **US Letter** page
  (`612 × 792 pt`), empty regions, `Settings` default
  (`UnitSystem::Si`, `show_units: true`, `precision: 4`), empty metadata,
  id allocator starting at 0.
- `Position { x, y }` points; `Size { width, height }` finite positive points;
  `Page { width, height }` finite positive ≤ `MAX_PAGE_DIMENSION_PT`.
  Position mutations reject non-finite coordinates. Page geometry mutations
  validate page bounds/dimensions.
- `Region { id, pos, kind }` with `RegionKind::Math(Statement)` or
  `RegionKind::Text(String)`. IDs are unique, monotonic, never reused after
  removal; `add` appends in insertion order.
- Reading order: page index first, then top-to-bottom and left-to-right by
  geometry, not insertion order, and never persisted. Equal-position ties must
  be stable per implementation/model contract (`tests` cover reading order).
- Equality compares title/pages/settings/metadata/region sizes/pages/regions
  and ignores internal monotonic allocator (recomputed from max ID on load).
- Mutation API: `regions`, `region(id)`, `replace_region_kind`,
  `set_region_position`, `move_region`, `remove_region`, `duplicate_region`
  (fresh ID, metadata copied, offset/size behavior per tests), `region_size`,
  `set_region_size`, `region_page`, `set_region_page`, `add_page`,
  `remove_page` (never drops regions; leaving at least one page), and reading
  order. Out-of-range/nonexistent IDs return `None`/`false`, never panic;
  page removal relocates/cleans region pages as tested.
- Region content text/math preserves exact strings (no trimming/normalising);
  metadata free-form JSON map.

## Native `.mcrab` format (RFC 0002)

- Constants: `FORMAT_NAME = "mathcrab.worksheet"`, `FORMAT_VERSION = 0`,
  `MAX_SUPPORTED_VERSION = 0`, `MAX_FILE_BYTES = 32 MiB`,
  `MAX_REGIONS = 100_000`, `MAX_JSON_DEPTH = 128`, `MAX_AST_DEPTH = 1024`,
  `MAX_METADATA_BYTES = 1 MiB`, `MAX_PAGE_DIMENSION_PT = 1_000_000`.
- Public API: `to_mcrab_string`, `to_mcrab_bytes`, `from_mcrab_str`,
  `from_mcrab_bytes`, `read_mcrab_reader`, `read_mcrab_path`,
  `write_mcrab_path`.
- Format contract:
  - one UTF-8 JSON object, strict JSON (no comments/trailing commas/NaN/
    Infinity/duplicate keys), no BOM, LF canonical output, exactly one trailing
    newline;
  - top-level `format`, `version` (non-negative integer 0), title, pages,
    regions, settings, optional metadata; fixed key order; two-space pretty
    indentation; empty arrays/objects inline; region IDs sorted ascending in
    canonical output; metadata keys sorted recursively; shortest round-trip
    f32/f64 decimal numbers; strings minimally escaped UTF-8, control escapes;
  - every model field/AST variant/statement (`Define`, `DefineFunction`,
    `Evaluate`, all `Expr`, `Bool`, `String`, `AffineQuantity`, comparisons,
    logical, arrays, ranges, indexes, calls) round-trips semantically and
    canonically;
  - reading order is not stored; region size omitted when absent; settings
    always emitted with effective values; optional metadata omitted when empty;
  - identifiers/function params follow the shared core/parser Unicode
    identifier grammar (`is_valid_identifier`), matching saved parser ASTs;
  - duplicate region IDs, invalid identifiers/AST shapes, non-finite/negative
    invalid positions/sizes/pages, invalid settings (`precision` 1..=15),
    oversized metadata/files/regions/depth fail validation rather than coerce.
- Errors (`McrabError`): `Io`, `InvalidUtf8`, `BomRejected`, `InvalidJson`,
  `UnsupportedFormat(String)`, `UnsupportedVersion { found, max_supported }`,
  `Validation { path, message }` path-qualified, `UnsupportedFeature { path,
  feature }` for unknown/reserved tags/fields. Unknown fields rejected
  fail-closed; malformed bytes never panic.
- Canonical guarantee: `from_mcrab_bytes(to_mcrab_bytes(w)) == w` and bytes→
  model→bytes byte-identical; sparse IDs canonicalize `next_id` to max+1;
  failed writes/reads leave no partial output/state; filesystem path helpers
  map I/O errors to `Io`.

## Read-only `.mcdx` importer

- OPC ZIP archive with worksheet XML at `mathcad/worksheet.xml`; locate
  namespace-tolerant local names; missing part → `MissingPart("mathcad/...")`.
- Supported math50 subset:
  `real` (including hex/octal/binary literals), `imag`, `complex`, `str`,
  `parens`, `range` (plain and stepped `sequence` form), `unitedValue` with
  `u:unitMonomial`/`u:unitReference` canonical-name and power conversion
  (including affine temperature literals), `id`, `apply` with arithmetic
  (`plus`, `minus`, `mult`, `div`, `pow`, `neg`, `sqrt`, `absval`),
  comparisons/logicals (`equal`, `notEqual`, `lessThan`, `lessOrEqual`,
  `greaterThan`, `greaterOrEqual`, `and`, `or`, `not`), identifier function
  application (with `sequence` arguments flattened), `define` (variable,
  `apply`-target, and `function`/`boundVars` definitions), and nested
  `eval`/`provenance`/result metadata wrappers. Unsupported math elements/
  operators (e.g. `matrix`, `symEval`, `factorial`, `placeholder`, `globalDefine`,
  others outside subset) return `McdxError::Unsupported { element }` with the
  offending local name (including non-identifier call callees); never guess.
- Text regions: extract inline plain text from XAML
  `FlowDocument`/`Run`/nested inline nodes. When `item-idref` resolves through
  `mathcad/_rels/worksheet.xml.rels` to a `*.XamlPackage`, decode its
  `Xaml/Document.xaml` FlowDocument; a missing relation falls back to inline
  text, while a malformed package/relationship target fails closed. Nested
  `<regions>` flatten recursively preserving text and math, including nested
  inline regions; embedded regions without coordinates inherit the parent
  region position. Worksheet `left`/`top`/`width`/`height` are WPF DIPs (96/in)
  and are converted to document points (72/in, factor `0.75`) via the reference
  `WpfUtils` rule; missing coordinates default to 0 and valid positive
  width/height populate `Region` size (non-positive sizes are invalid).
- Error variants: `Io`, `Zip`, `Xml`, `MissingPart(String)`, `Unsupported {
  element }`, `Invalid(String)`; malformed archives/XML/invalid values/
  unsupported nodes return errors without panic or partial model.
- Limits: decompressed worksheet XML, `*.XamlPackage`, and
  `Xaml/Document.xaml` each ≤ 64 MiB; region container depth ≤ 64; expression
  depth ≤ 256; resource failures explicit.
- Importer is read-only: no `.mcdx` writer exists in scope.

## Required test coverage

TP-06 `tests/mcrab_conformance.rs`: model mutations/page management/id
allocation/equality/reading-order tie cases; canonical schema examples and
all AST/Statement nodes; key order/ID/metadata sorting; number fidelity
`-0.0`, subnormals, large/small exponents, f32 positions; every `McrabError`
variant with path-qualified validation; BOM/UTF-8/duplicate JSON keys/strict
JSON; unknown fields/reserved tags; limits exact boundaries (file size,
regions, JSON/AST depth, metadata bytes, page dimension, precision); atomic
path read/write failures/temp cleanup; idempotent round trips and no-panic
hostile inputs.

TP-07 `tests/mcdx_conformance.rs`: synthetic zip builders only; worksheet part
with leading slash/namespaces; missing/malformed archive/XML; every supported
operator/node and errors for each unsupported family/element; nested regions
flattening order/coordinates/defaults/inherited parent position; text XAML
inline extraction, XamlPackage decoding, malformed packages, and fallback
behavior; hex real/invalid values; depth/XML size limits; malformed inputs
never panic; imported worksheet can be written as canonical `.mcrab` and
re-read.
