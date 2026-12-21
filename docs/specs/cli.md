# CLI Conformance Spec

- **Status:** Active
- **Area:** cli
- **Rust target:** `mathcrab-cli`
- **Authority:** `crates/mathcrab-cli/src/{main,args,eval,render}.rs` docs/help,
  `tests/cli.rs`, `src/args.rs` tests, `src/eval.rs` tests, `src/render.rs`
  tests, RFC 0001/0002.

## Invocations and options

Usage/help surface:

- `mathcrab <file>` — evaluate a text worksheet, or a `.mcrab` worksheet if
  extension is `.mcrab` (case-insensitive); exits according to result.
- `mathcrab -e "<expr>"` — evaluate one expression; exactly one expression arg.
- `mathcrab run [--format text|json] [--mcdx] <file>` — evaluate reading order.
- `mathcrab import [--format text|json] <file.mcdx>` — always `.mcdx` input;
  `--mcdx` also accepted; `--format text|json` and `--format=...` supported.
- `mathcrab check [--format text|json] [--mcdx] <file>` — parse/evaluate and
  report errors only (text success summary `ok: N statement(s)`/`ok: N
  region(s)`; errors on stderr).
- `mathcrab convert [--format text|json] [--force] <input.mcdx> <output.mcrab>`
  — import and write canonical `.mcrab`; output extension must be `.mcrab`
  case-insensitive; reject existing output unless `--force`; no partial output
  on failure/import error.
- `--help`/`-h`, `-V`/`--version` (version prints `mathcrab <pkg version>`);
  `--` ends options; options may appear in any order for subcommands and
  `--format=value` is accepted. Unknown options/missing values/extra args/bad
  format values are usage errors.
- Input kind detection for `run`/`check`: `--mcdx` wins; else `.mcdx` by case-
  insensitive extension → `.mcdx`, `.mcrab` → `.mcrab`, anything else → text.
  `import` forces `.mcdx`.

## Exit codes and stream behavior

Deterministic exit codes:

- `0` success.
- `1` worksheet parse or evaluation error (individual lines/regions fail).
- `2` invalid command-line usage (message + compact usage to stderr; nothing
  successful on stdout).
- `3` input/output error (missing/unreadable file, invalid UTF-8 text file,
  write failure, refusing overwrite without `--force`).
- `4` `.mcdx` import or `.mcrab` format/validation error (including malformed
  archive/format/unsupported version/field).

Evaluation rules:

- Text worksheets: lines processed top-to-bottom; trim each line; skip empty
  and `#`-comment lines; parse/evaluate line-by-line against one accumulated
  `Environment`; a failure reports `line N: <message>` on stderr and does not
  stop later lines; final exit `1` if any failure; success output is legacy
  formatted `{line:<40} → {formatted}` on stdout.
- Workshop/region files: math regions execute in worksheet reading order
  (text regions skipped); definitions accumulate; one failed region reports
  `region <id> (<x>, <y>): <message>` and continues; `check` outputs no
  per-region success lines, only summary on success/JSON; exit `1` if any
  failure. Display formatting of worksheet results uses the worksheet
  `settings.precision` (clamped `1..=15`) and `settings.show_units`, with
  derived-SI simplification and Unicode exponents as in the desktop app.
- `-e`: same statement evaluation/formatting as legacy line, exit 0/1.
- Deep recursion near RFC limit must not overflow the default thread stack:
  CLI runs on a larger (16 MiB) stack thread; test `fact(100000)` reports
  recursion limit cleanly.
- JSON mode (`--format json`): output is compact single-line JSON (one trailing
  newline) with deterministic stream: evaluation errors still go to stderr as
  text, JSON report goes to stdout, exit code unchanged. Shapes:
  - `run`/`import`:
    `{"ok":bool,"command":"run"|"import","source_kind":"text"|"mcdx"|"mcrab","results":[...],"errors":[...]}`
    success result fields: `line`/`input` OR `region_id`/`x`/`y`, plus
    `value` (JSON real number or `null` for non-real/complex/non-number),
    `dimension` (dimension string or `""`), `display` formatted string;
    error: location fields + `message`.
  - `check`:
    `{"ok":bool,"command":"check","source_kind":..., "checked":N,"errors":[...]}`
  - `convert` success:
    `{"ok":true,"command":"convert","source_kind":"mcdx","target_kind":"mcrab","input":"...","output":"...","regions":N}`
  - error responses for load/convert use `"ok":false` and `errors:[{"message":"..."}]`
    with command/source_kind/target_kind as applicable; `run`/`import` load
    failure includes `results:[]`; `check` load failure has `checked:0`.
  - JSON strings escape quotes, controls, backslashes; non-finite numeric
    values serialize as `null` where applicable; floating formatting is stable.
- Text output for region: `region <id> (<x>, <y>) → <display>`;
  convert success `converted <in> -> <out> (<n> region(s))`.
- Load error mapping: filesystem read errors → exit 3; `.mcdx` import or
  `.mcrab` load/validation errors → exit 4; messages include path context and
  go to stderr; JSON error object also on stdout.

## Required test coverage (TP-08)

New `tests/conformance_cli.rs` (use temp dirs/synthetic generated files; do
not edit existing `tests/cli.rs`) must cover:

- Argument parser boundaries: every command/flag ordering, `--format=json` and
  split form, `--`, `-`/dash paths, help/version with extra args, non-UTF8 args
  where feasible, exact usage error + exit 2.
- Extension/case detection for `.mcrab`, `.MCRAB`, `.mcdx`, `.MCDX`, other/text,
  `--mcdx` override, `import` forced mcdx.
- Legacy text behavior: comments/blank lines, trim, line numbers on failures,
  accumulated environment across errors, success/failure exit codes, `-e`
  identity, formatted spacing and display edge cases.
- Region reading order for `.mcrab`/imported `.mcdx`, text regions skipped,
  line/region location fields in text/JSON, failure continuation, check summary
  singular/plural.
- JSON schemas exact keys/types/order-independent assertions for real/complex/
  bool/string/quantity/array/function/error results, `null` value cases,
  escaping, deterministic repeated runs, load/convert error JSON.
- Exit-code matrix across all errors (usage 2, missing/unreadable/UTF8/refuse
  overwrite/write failure 3, malformed mcdx/mcrab/unsupported version 4,
  eval/parse 1).
- `convert`: canonical output bytes equal `mathcrab-document` writer, force
  overwrite semantics, output extension validation, input import failures leave
  no output file, write errors cleanup, JSON/text success and error shapes.
- Hostile inputs: deep nesting, malformed JSON/XML/zip, huge/odd Unicode,
  abrupt EOF, malformed text; never panic and always return documented exit
  code; deep recursion test reports clean error.
