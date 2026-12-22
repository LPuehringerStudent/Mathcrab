# Desktop App Conformance Spec

- **Status:** Active
- **Area:** ui/app
- **Rust target:** `mathcrab-app`
- **Authority:** RFC 0003, accepted implementation decisions in PR #54,
  `docs/typesetting.md`, `crates/mathcrab-app/src/*` module docs,
  `crates/mathcrab-app/tests/*`.

## Boundary and architecture

- Only `app.rs` and its private submodules in `app/` may depend on egui/eframe. All other modules are pure/toolkit-
  independent and unit/headlessly testable; `egui_kittest` headless tests are
  permitted in `crates/mathcrab-app/tests/` and require no display/GPU.
- Public module map: `domain`, `dependency`, `recalc`, `scheduler`, `editor`,
  `history`, `session`, `layout_map`, `text_layout`, `render_bridge`,
  `worksheet_authoring`, `document_history`, `document_io`, `export`,
  `page_setup`, `prefs`, `platform`, `view_model`, `startup`, plus `app`.
- RFC 0003 stack frozen for this baseline: egui/eframe 0.38.1, rfd 0.18.0,
  krilla 0.8.2, directories 6.0.0, egui_kittest 0.38.1, MSRV 1.96; PDF uses
  bundled OFL Liberation Sans regular/italic/bold; no direct parley/fontique
  dependency; OS print/open hooks live in `platform.rs`. No network calls.

## Domain and evaluation (`domain.rs`)

- `Document::new_blank()` yields `"Untitled"`, clean, one default page;
  `from_worksheet` clean/unsaved; `display_name` prefers file name then trimmed
  non-empty title then `"Untitled"`; `window_title` appends `" *"` when dirty,
  format `"{name}{marker} - Mathcrab"`; `mark_dirty`.
- `load_document(path)` returns clean `Document` on valid `.mcrab`; missing/
  malformed files return `DocumentError { path, source }` with no partial doc.
- Evaluation in reading order against one `Environment`: math regions produce
  formatted `Value`/`Error`/stale/pending `EvalOutcome`; empty math spaces
  placeholders; text regions kept verbatim/wrapped; parse-invalid source keeps
  last valid AST stale; errors attach per-region and do not abort independent
  regions; definitions visible down/left-to-right order; default formatting
  options; region display includes source/result geometry.
- `evaluate_worksheet`, `..._with_editor`, `..._with_engine`, `..._with_
  evaluations` must agree for equivalent documents; deterministic output.

## Dependency analysis and incremental recalculation

- `dependency.rs`: extract all free identifiers/uses and defines for every
  `Expr`/`Statement` variant, including function captures/parameters/nested
  calls, indexing, ranges, matrices, affine units/constants/units exclusion;
  reading-order redefinition semantics; cycle detection defensive and
  deterministic; `RegionId` maps.
- `recalc.rs`:
  - `RegionState`: NotRun, Empty, Ok, Stale, Pending, Error with `as_str`
    labels and predicates `is_ok/is_stale/is_pending/is_error`.
  - `RegionSpec` constructors math/invalid_math/empty_math/text;
    `source_revision` changes on source/spec change; effective AST retained for
    parse-invalid; text/empty no eval.
  - `IncrementalEngine` + `full_recompute`: recompute changed regions and exact
    transitive dependents only; unrelated caches preserved; clean region
    bindings reconstructed into environment before later changes; stale markers
    for pending/parse-invalid/upstream parse-invalid; errors attach without
    stopping unrelated regions; cycles don't hang; outcome signature/equality
    matches full recompute across random edit/move/delete sequences.
  - `RegionEvaluation` exposes state/parse_invalid/stale_dependency/result/
    source_revision/uses/defines; `outcome_signature` stable ignoring
    unobservable captured map internals but preserving displayed values/errors.
- `scheduler.rs`: `DEFAULT_DEBOUNCE_MS = 75`, `MAX_QUEUED_JOBS = 8`,
  `MAX_PENDING_REGIONS = 4096`; `DebouncedScheduler::new/note_edit/advance_to/
  poll_ready/flush_now/next_deadline_ms/is_pending/pending_region_count/
  queued_job_count/is_current/cancel`; virtual-time only; coalesce edits,
  generation increments, stale job completions discarded, bounded queues,
  flush bypasses debounce, cancel discards pending/current generation.
- Background jobs (`recalc::EvalJob`/spawn_eval_job): generation-tagged results
  discarded if stale; cancellation; no UI state mutation off-thread.

## Editor, sessions, history and authoring

- `editor.rs`: `Selection` anchor/focus/start/end/is_empty/caret/byte_range/
  clamping; grapheme-safe boundaries/snap/next/prev for Unicode clusters;
  `EditBuffer` text/selection/caret/selected_text/restore/set_caret/set_
  selection/select_all/select_word_at/replace_selection/insert_char/
  insert_text/insert_newline/replace_range/delete_backward/delete_forward/
  delete_selection/copy/cut/paste/move left/right/home/end/doc start/end/up/
  down with extend; UTF-8 never split, selection collapsed consistently;
  templates (`Template::ALL`: Fraction, Power, Sqrt, Parentheses) insert valid
  linear syntax, selection replacement, caret placement in first placeholder,
  single transaction; IME surrounding deletion bounded before/after chars.
- `history.rs`: `MAX_HISTORY_ENTRIES = 500`, `MAX_HISTORY_BYTES = 64 MiB`,
  `COALESCE_WINDOW_MS = 500`; `EditHistory` record/break_coalescing/undo/redo/
  can_undo/can_redo/undo_len/redo_len/estimated_bytes/last_undo/clear;
  typing bursts at same caret coalesce within window, structural edits break,
  redo cleared on new edit, bounds enforced.
- `session.rs`: `parse_source` → ParseState (empty/valid/invalid with span
  diagnostics); `EditorSession` open/edit/parse/events/selection/undo/redo/
  reset; canonical source round-trips supported AST; empty source valid
  placeholder; invalid source stores a `ParseDiagnostic` (char position + UTF-8
  byte span) and retains the last valid statement for evaluation per the
  session tests; template/paste/cut/IME are single transactions; selection movement breaks
  coalescing; history restored with source/selection; errors include span.
- `worksheet_authoring.rs`: constants `MOVE_STEP_PT = 10`,
  `RESIZE_STEP_PT = 10`, `DUPLICATE_OFFSET_PT = 16`, min content 16×12,
  `PAGE_STACK_GAP = PAGE_GAP`; functions create/duplicate/delete/move/resize
  regions, add/remove pages, page-at-doc-point/nearest-page/clamp position;
  geometry across page gaps, bounds, stable IDs, metadata preserved, at least
  one page remains.
- `document_history.rs`: unified undo/redo across text edits and region/page
  authoring (insert/delete/move/resize/style), coalescing rules, selection
  restore, bounded byte/entry limits, redo cleared on new edit; structural
  entries interleave correctly.

## Layout, geometry, view, preferences, I/O

- `render_bridge.rs`: `MAX_DRAW_DEPTH = 512`, `MAX_DRAW_OPS = 200_000`,
  `MAX_MATRIX_DIM = 4096`; `Point`/`Rect` sanitization/contains/right/bottom;
  `DrawOp` variants TextRun/Rule/Line/Polyline/...; `text_width_estimate`;
  `layout_to_draw_ops`/`math_layout_to_draw_ops` flatten box tree into
  deterministic back-to-front ops with span mapping, fractions/rules/scripts/
  radicals/matrices, bounds, malformed/jagged metadata tolerance, no panic.
- `text_layout.rs`: `TEXT_ADVANCE_EM = 0.55`; `wrap_text` hard newlines/soft
  wrap/UTF-8 scalar/grapheme-safe; `TextGeometry` line_count/height/caret_x/
  caret_rect/selection_rects/hit_test/line_top; deterministic wrapping/caret/
  selection/hit-test round trips.
- `layout_map.rs`: deterministic metrics constants 0.6/0.8/0.2; `CaretGeometry`,
  `LayoutSpan` char count/width/rect/caret/slot/source mapping/selection;
  `MathGeometry` from math layout and linear fallback; fraction/script/radical
  source-span mapping, unicode/grapheme boundaries, unmatched fallback no panic;
  caret/selection/hit-test round trips; `deterministic_metrics_match`.
- `view_model.rs`: `MIN_ZOOM = 0.25`, `MAX_ZOOM = 4.0`, default 1.0/pan 40,40;
  `WorksheetView` eval summary/page origins/region rects/hit_test/page_at/
  total_bounds; `ViewState` zoom/pan/screen<->doc transforms/zoom_at/reset;
  `ViewportModel` selection from canvas point/region screen rect; multi-page
  vertical stacking; transforms invert within tolerance; zoom clamping/anchors.
- `page_setup.rs`: Letter 612×792, A4 595.276×841.89, default margin 36, max
  144, min content 72; `PageSize`/`PageOrientation` parse/as_str/label;
  `Margins::uniform/sanitized/sanitized_for`; `PageSetup` sanitized/dimensions/
  page/matches_page/content_rect/summary/apply_to_worksheet_pages; invalid/
  negative/non-finite clamp; deterministic explicit application.
- `prefs.rs`: JSON preferences in OS config dir via `directories`; defaults on
  missing/corrupt; theme cycle/system/light/dark, zoom clamp 0.25..4, recent
  files bounded/deduplicated/existing-path filter, page setup/reduce motion
  round trip, file format error handling.
- `document_io.rs`: `AUTOSAVE_INTERVAL_MS = 1500`, `MAX_RECOVERY_SNAPSHOTS=32`,
  `MAX_RECOVERY_SCAN_ENTRIES=1024`, recovery dir/key/path stability and mapping
  to preferences sibling; `write_bytes_atomic` temp+rename, cleanup on failure;
  `save_worksheet_atomic` canonical bytes and no partial target; recovery
  snapshot write/list/remove/remove-for/remove-all, corrupt snapshots ignored,
  bounded scan/listing, display name derivation.

## Export, platform, startup, GUI adapter

- `export.rs`: vector PDF via krilla with bundled Liberation Sans regular/
  italic/bold (OFL license embedded as attachment); deterministic page layout
  from worksheet/pages, page setup/selection (`AllPages`/`SinglePage`); limits
  `MAX_EXPORT_PAGES=4096`, `MAX_EXPORT_REGIONS=100_000`,
  `MAX_EXPORT_DRAW_OPS=2_000_000`, `MAX_EXPORT_TEXT_BYTES=16 MiB`,
  `MAX_EXPORT_PAGE_DIMENSION_PT=1_000_000`; errors `NoPages`,
  `PageOutOfRange`, `InvalidPage`, `TooManyPages/Regions/DrawOps/TooMuchText`,
  `FontUnavailable`, `Pdf`, `Io`; valid PDF structure/page count/embedded
  subset fonts/license/selectable text where feasible; missing glyphs never
  panic; bold-italic falls back to bold; failed export leaves no partial target;
  screen/export geometry consistency for fractions/radicals/arrays/text.
- `platform.rs`: OS-gated open/print only; Unix/macOS `lp` for print, Windows
  PowerShell print verb via env var, macOS `open`, Linux `xdg-open`, Windows
  `cmd /C start`; WASM/unknown `Unsupported`; spawn failures return `Spawn {
  program, source }`; detached stdio; no panic. Unit tests must not launch real
  print/viewer processes; test pure/environment-independent behavior and
  platform gating, or use a safe fake-path only where existing patterns allow.
- `startup.rs`: `parse_args` accepts `--open <path>`, `--open=<path>`, single
  positional, `--` end-of-options; rejects missing/empty/duplicate paths and
  unknown flags; preserves OsString path handling.
- `app.rs` (headless egui_kittest workflows): open `.mcrab` via fixture/
  startup, render math/text regions with baseline geometry, zoom/pan/hit-test,
  editing/selection/caret through fraction layout, IME/templates/clipboard,
  undo/redo, region/page authoring drag/resize/keyboard, save/autosave/recovery/
  discard, stale/error/result markers, export PDF current/all pages and status
  errors, print/open fallback status, toolbar/shortcuts/menu accessibility
  roles/labels/focus/tab order, dialog/escape/Esc cancellation, system theme/
  light/dark/reduce-motion preferences, page setup dialog apply/undo, keyboard-
  only create/edit/move/resize/save/export walkthrough; malformed input shows
  error banner without panic; no network.

## Required test coverage

TP-09 covers pure domain/dependency/recalc/scheduler invariants and randomized
incremental-vs-full recomputation, stale/parse recovery, move/delete/reorder,
generation cancellation, boundaries. TP-10 covers editor/session/history/
authoring/document_history/layout_map/text_layout/render_bridge/page_setup/
prefs/document_io/view_model exact geometry and state machines, UTF-8/Unicode
edge cases, bounds, atomic file behavior with tempdirs. TP-11 covers export PDF
structure/selection/limits/fonts/license/atomic writes, startup/platform safe
tests, and missing headless GUI/accessibility/keyboard/theme/page-setup
scenarios. Prefer pure module tests over slow GUI tests; existing tests remain
authoritative coverage to audit, not duplicate.
