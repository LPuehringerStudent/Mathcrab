# RFC 0003: Desktop GUI toolkit and editor architecture

- **Status:** accepted
- **Author:** rfc3-agent
- **Created:** 2026-12-16
- **Decided:** 2026-12-21
- **Issue:** [#9](https://github.com/LPuehringerStudent/Mathcrab/issues/9); decision review [#22](https://github.com/LPuehringerStudent/Mathcrab/issues/22)
- **Affects:** `crates/mathcrab-app/**`, future render adapter contract with `crates/mathcrab-render/**`, root workspace manifest (MSRV and app dependencies, coordinator-owned)

## Context

Mathcrab is a Rust workspace (MIT OR Apache-2.0, `unsafe_code = "forbid"`, edition 2024,
declared `rust-version = "1.85"`, CI on stable) for a Mathcad-style calculation worksheet.
The core crates currently provide:

- `mathcrab-units` — `Dimension`, `Quantity`, unit lookup;
- `mathcrab-core` — `Expr`, `Statement`, `Environment`; sequential top-to-bottom,
  left-to-right evaluation; definitions visible to later regions;
- `mathcrab-parser` — linear text input (`F := 3 kg * 9.81 m/s^2`) to `Statement`;
- `mathcrab-document` — `Worksheet`, `Region`, `RegionKind::{Math, Text}`, positions in
  points, reading order defined by top-then-left coordinates;
- `mathcrab-render` — currently only `to_text`; WP-04 (#6) will add a typesetting box
  layout tree (`Box`, `Row`, `Fraction`, scripts, radical, matrix) with no GUI dependency;
- `mathcrab-app` — a placeholder binary that prints a message.

`docs/roadmap.md` puts the desktop app in **0.3**: choose GUI toolkit, math typesetting and
WYSIWYG math editing, text regions, pages, printing/PDF export; WebAssembly is a "Later"
item. `docs/architecture.md` leaves the GUI toolkit explicitly open.

This RFC makes one decision: **which Rust-native UI stack and editor/rendering
architecture Mathcrab's desktop app will use**. It is docs-only. The implementation belongs
to future `mathcrab-app` work package(s) (WP-13+ in `docs/plan.md`), after the box-layout
contract from WP-04 and the worksheet format from RFC 0002 are settled.

The app has unusual requirements compared with a forms/crud GUI: it must paint a
free-form page of precisely typeset math boxes; map pointer hits and caret positions
between those boxes and a linear source representation; process keyboard/IME input at low
latency; recalculate only what changed; undo/redo reliably; and export/print vector pages
that look identical to the screen. The toolkit decision is therefore dominated by
**custom painting and edit-control control**, not by the number of ready-made widgets.

### Facts checked for this RFC

Crate versions, licenses, MSRVs and feature sets below were checked on crates.io on
2026-12-16. Compile-time statements are qualitative engineering estimates, not measured
benchmarks for this repository; the app work package must measure them before locking the
dependency set. No proprietary assets, fonts or screenshots are included in this RFC.

## Goals / non-goals

### Goals

- Choose a toolkit with a license compatible with the workspace's `MIT OR Apache-2.0`
  distribution.
- Give the custom math renderer a precise coordinate system, clipping and input stream on
  all desktop platforms, with a credible path to WebAssembly later.
- Keep `mathcrab-render`, `mathcrab-document`, and evaluation engine toolkit-independent
  so the UI layer can be replaced or tested headlessly.
- Specify a concrete, incremental architecture for state, editing, rendering, evaluation,
  undo/redo, dialogs, printing and PDF export.
- Produce a testable requirements checklist and a phased milestone map with the rest of
  `docs/plan.md`.

### Non-goals

- No code, dependency changes or app skeleton in this work package.
- No ECMAScript/web-app architecture or server backend.
- No final visual design/branding.
- No requirement that the toolkit provide native platform widgets; a themeable custom-drawn
  UI with native window chrome and native file dialogs is acceptable.
- No full MathML/LaTeX editor in the first milestone; the initial editor is linear source
  text with live typeset rendering, as detailed below.

## Requirements checklist for `mathcrab-app`

These are the acceptance requirements the chosen architecture must satisfy. `MUST` items
are required for the first usable app (0.3), `SHOULD` items are expected before 0.4, and
`COULD` items are stretch goals.

### Licensing and build constraints

- [ ] **MUST**: app and all runtime dependencies can be distributed under
      `MIT OR Apache-2.0`; no GPL/AGPL-only runtime dependency and no non-OSI attribution
      license.
- [ ] **MUST**: no `unsafe` code in workspace crates (`unsafe_code = "forbid"`).
- [ ] **MUST**: builds on Linux (X11 and Wayland), Windows, and macOS with stable Rust.
- [ ] **MUST**: root workspace `rust-version` reflects the real MSRV of the selected deps
      (see Open Questions; egui 0.38.1 requires Rust 1.95, and parley 0.14.0 / fontique
      0.14.0 require 1.96).
- [ ] **MUST**: a `wasm32-unknown-unknown` compile check for app non-platform modules (or
      the full app from M1) is kept green; Web build is shipped as a milestone later.
- [ ] **SHOULD**: clean debug build of `mathcrab-app` stays within an agreed budget
      (target: under 4 minutes on a typical 8-core developer machine; measure and record
      in the implementation PR).
- [ ] **MUST**: no proprietary Mathcad fonts, icons, images or sample worksheets in the
      repo or app bundle; bundled fonts are open-licensed (OFL/Apache/MIT).

### Worksheet and document model

- [ ] **MUST**: open/save `.mcrab` through `mathcrab-document` per RFC 0002; app never
      serialises its own ad-hoc document schema.
- [ ] **MUST**: load `.mcdx` read-only through `mathcrab-document::mcdx` when WP-03 lands.
- [ ] **MUST**: worksheet is a free-form page of positioned regions (math and text), with
      Mathcad-like reading order: top-to-bottom, then left-to-right.
- [ ] **MUST**: show page boundaries and support multiple pages in layout/preview.
- [ ] **MUST**: region create, select, move, resize, delete, duplicate, z-order for
      overlapping regions, and drag-and-drop repositioning.
- [ ] **MUST**: unsaved-changes indicator, Save, Save As, Open, New; recent files list;
      safe atomic write (temp file + rename) and graceful error for malformed files.
- [ ] **SHOULD**: autosave/recovery snapshot of unsaved documents in the OS app-data
      directory (`directories 6.0.0`), with cleanup on successful save.
- [ ] **COULD**: read-only or editable `.mcdx` round-trip once compatible.

### Math editor

- [ ] **MUST**: edit a math region's linear source text with live typeset rendering from
      `mathcrab-render` (WYSIWYG output, text-first input model for M1/M2).
- [ ] **MUST**: caret, selection, anchor/focus selection ranges, click/drag selection,
      double-click word selection, Shift+Arrow selection, Home/End, Ctrl/Cmd+A, Copy/Cut/
      Paste, and Delete/Backspace behave consistently with native text editing.
- [ ] **MUST**: pointer hit-testing and caret placement map through fraction, superscript/
      subscript, radical and matrix layout boxes via source spans; clicking a rendered
      numerator puts the caret in the numerator's source range.
- [ ] **MUST**: IME composition (CJK, dead keys) renders preedit at the caret and commits
      text into the edit buffer; composition is not parsed as math until committed.
- [ ] **MUST**: math templates insert valid linear syntax around the selection/at caret:
      fraction (`(a)/(b)`), power (`a^(b)`), square root (`sqrt(a)` when parser supports
      calls), parentheses, subscript when parser supports it. Each template is one undo
      step and leaves the caret in the first placeholder.
- [ ] **MUST**: parser errors are displayed inline at the offending source span and the
      last valid result is marked stale rather than shown as current.
- [ ] **MUST**: an empty math region is valid to create and shows a focused placeholder;
      it produces no evaluation error until it is non-empty.
- [ ] **SHOULD**: display a rendered source/linear-text fallback toggle (`Alt+T`) for
      debugging and accessibility.
- [ ] **SHOULD**: copy/paste math as linear text across regions and between app instances;
      preserve reproducibility (pasted text must parse back to the same AST).
- [ ] **COULD**: MathML/LaTeX import/export and direct structural (box-tree) editing with
      placeholder navigation; these follow only after the linear editor and layout maps
      are stable.

### Text regions and worksheet authoring

- [ ] **MUST**: text regions with multiline editing, word wrap to region width, and
      selection/caret consistent with the math editor's input handling.
- [ ] **MUST**: bold/italic style on a selection and heading/body text styles.
- [ ] **SHOULD**: inline math inside a text paragraph (inline layout box) once the
      paragraph layout is stable; otherwise a documented phase-2 feature.
- [ ] **MUST**: toolbar and keyboard shortcuts for region operations; all commands
      discoverable from menus/shortcuts.
- [ ] **COULD**: command palette.

### Evaluation and recalculation

- [ ] **MUST**: evaluate visible worksheet regions in reading order using `mathcrab-core`
      (and the accepted RFC 0001 value model when implemented).
- [ ] **MUST**: results display next to the region with units; result formatting follows
      RFC 0001 once accepted.
- [ ] **MUST**: dependency-aware invalidation: editing a definition recomputes that region
      and affected later regions; unrelated regions keep cached layouts/results.
- [ ] **MUST**: evaluation is debounced during typing (target 75 ms idle) and runs off the
      UI thread when the dirty set exceeds the synchronous threshold (initial threshold:
      128 regions or 8 ms); stale results are visibly marked until replaced.
- [ ] **MUST**: parse/eval errors attach to the region and do not abort evaluation of
      unrelated regions; errors are actionable and referenced to the offending text.
- [ ] **MUST**: cycle/unresolved errors and forward references produce an error, never a
      hang or panic; all loops/recursion over user documents are bounded.
- [ ] **SHOULD**: dependency highlighting / "go to definition" for identifiers.
- [ ] **MUST**: malformed or deeply nested input never panics the app (property/fuzz test).

### Rendering and interaction

- [ ] **MUST**: typeset from `mathcrab-render` layout boxes only; the app must not
      reimplement math layout.
- [ ] **MUST**: support zoom (25%-400%), pan, scroll, high-DPI scaling, and crisp rules
      on fractional display scales.
- [ ] **MUST**: fractional/superscript/subscript/radical/matrix/text regions render with
      correct baseline alignment; no glyph clipping at zoom or DPI changes.
- [ ] **MUST**: text shaping supports Latin, Greek math symbols, CJK and common math
      operators through the bundled+system font fallback chain; missing glyphs show a
      visible replacement glyph instead of dropping text.
- [ ] **MUST**: selection highlight and caret are drawn from layout geometry, not guessed
      from font metrics in the widget layer.
- [ ] **MUST**: 60 fps scrolling/editing target for a typical 100-region page on reference
      hardware; frame budget p95 <= 16 ms, with a recorded baseline.

### Undo/redo and clipboard

- [ ] **MUST**: app-level undo/redo covers text edits, template inserts, region
      insert/delete/move/resize, and text style changes.
- [ ] **MUST**: typing coalesces into one transaction per burst; a drag/resize is one
      transaction on pointer-up; template insertion is one transaction.
- [ ] **MUST**: undo/redo restores selection/caret, and triggers the same incremental
      recalculation path as a forward edit.
- [ ] **MUST**: history is bounded (initial limit: 500 transactions or 64 MiB estimated,
      whichever is reached first) and clearing on document close.
- [ ] **MUST**: one undo stack per document, not per widget; standard Ctrl/Cmd+Z and
      Shift+Ctrl/Cmd+Z (and Ctrl+Y on Windows/Linux) are wired globally before text
      widgets consume them.
- [ ] **MUST**: clipboard supports math linear text and plain text; Cut deletes after
      copying; Paste inserts at caret/selection and preserves UTF-8 boundary correctness.
- [ ] **SHOULD**: drag-and-drop regions within the worksheet, reorderable via keyboard
      (`Alt+Arrow`), and drop `.mcrab` files onto the window to open.

### File dialogs, printing, PDF, configuration

- [ ] **MUST**: native file dialogs for Open/Save/Save As/Export on Linux, Windows and
      macOS via `rfd 0.18.0`; browser file pickers/download path for WASM later.
- [ ] **MUST**: vector PDF export of the current page or whole worksheet using the same
      `mathcrab-render` layout and font data as screen rendering; selectable text where
      feasible, embedded/subset fonts, embedded license notices.
- [ ] **MUST**: print path: generate PDF to a temporary file and print through the OS
      print mechanism (`printers 2.3.0` on Unix/Windows, fallback to opening the PDF in the
      system viewer); if native printing fails, offer "Open PDF" rather than crash.
- [ ] **MUST**: page setup (Letter/A4; portrait/landscape; margins) persisted with app
      preferences or document as decided by RFC 0002.
- [ ] **MUST**: preferences in a human-readable file under OS config dir (appearance,
      recent files, page size, autosave); loading corrupted preferences falls back to
      defaults without blocking document open.
- [ ] **MUST**: PDF/print output contains no UI chrome, selection highlights, carets or
      error overlays unless explicitly enabled.

### Accessibility and platform quality

- [ ] **MUST**: expose each region, menu item, button, text field and dialog to AccessKit
      with an accessible name/role; custom-painted math regions expose at least a
      region-level accessible label (linear source + rendered result/error).
- [ ] **MUST**: keyboard-only path to create, edit, evaluate, save and export a worksheet;
      visible focus indicator; logical tab order; Esc cancels edits/dialogs.
- [ ] **MUST**: respect system light/dark theme and reduce-motion preference; persistent
      chosen theme.
- [ ] **MUST**: clear error UI for missing files, unwritable locations, failed saves and
      failed PDF writes; no silent data loss.
- [ ] **SHOULD**: screen-reader announcement for evaluation result/error changes.
- [ ] **SHOULD**: Linux Wayland and X11 both work; Windows 10/11 and macOS 13+ are smoke
      tested per release.
- [ ] **MUST**: no network calls at runtime; app works fully offline.

### Test and CI requirements

- [ ] **MUST**: domain/editor/eval/undo logic lives outside egui widgets and is unit-tested
      headlessly without a windowing system.
- [ ] **MUST**: integration tests use `egui_kittest 0.38.1` (headless) for key flows:
      create math region, type expression, template, undo/redo, open/save round-trip,
      export PDF.
- [ ] **MUST**: `cargo fmt --all --check`, strict `cargo clippy --workspace --all-targets
      -- -D warnings`, `cargo test --workspace`, `cargo doc --workspace --no-deps` remain
      green; app runs as a compile target on Linux/Windows/macOS CI.
- [ ] **SHOULD**: visual regression snapshots for the math layout painter and PDF output
      on synthetic fixtures (generated in-repo, never proprietary worksheets).

## Candidate evaluation

### Shortlist and licensing

Candidates were checked on crates.io on 2026-12-16. Versions listed are current releases
at that date.

| Candidate | Version(s) | License | MSRV (crate metadata) | Notes |
|---|---|---:|---:|---|
| **egui / eframe** | 0.38.1 | MIT OR Apache-2.0 | 1.95 | Immediate-mode Rust UI; `epaint` renderer; native + WebAssembly via `eframe`; AccessKit built in |
| **iced** | 0.14.0 | MIT | 1.88 | Elm-style retained/reactive app model; `cosmic-text` shaping; canvas/geometry widgets; native + WASM |
| **slint** | 1.19.1 | GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0 | 1.95 | Declarative `.slint` DSL; renderers femtovg/software/skia/vello; AccessKit feature; attribution conditions |
| **xilem / masonry / vello** | 0.5.0 / 0.5.0 / 0.12.1 | Apache-2.0 (vello: Apache-2.0 OR MIT) | 1.96 (README) / 1.100 (crate metadata) | Linebender experimental reactive UI; Masonry widget tree; Parley/Fontique text; Vello GPU 2D; AccessKit |
| **gpui** | 0.3.0 | Apache-2.0 | none (tracks latest stable) | Zed's GPU-accelerated framework (Metal/DirectX/wgpu); native + WASM; AccessKit; pre-1.0, no MSRV guarantee |
| **gtk4-rs / relm4** | 0.11.5 / 0.11.0 | MIT bindings to LGPL-2.1+ GTK4 | — | Native widgets on Linux; Pango shaping; Cairo/Snapshot drawing; external system library, weak Windows/macOS/WASM story |
| **Freya / Dioxus desktop** | 0.6.0-alpha.5 / 0.8.0-alpha.4 | MIT / MIT OR Apache-2.0 | — | Skia-based Rust UI / webview-based Dioxus desktop; both alpha; less control over math layout |
| **Makepad** | 0.x (not a stable crates.io release line) | MIT | — | Shader-first live-reload DSL; interesting visually, small ecosystem and immature release/docs; not shortlisted |
| **Druid** | 0.8.3 (last release 2023) | Apache-2.0 | — | Superseded by Xilem/Masonry; unmaintained; rejected |

Licence findings that affect eligibility:

- **egui, iced, xilem/masonry/vello, gpui, Freya** are permissively licensed and compatible
  with Mathcrab's `MIT OR Apache-2.0` distribution.
- **slint** is not permissively licensed. The royalty-free 2.0 option allows use in
  desktop/mobile/web applications but requires either the `AboutSlint` widget in an
  accessible About screen or the Slint attribution badge on a public download page, and it
  restricts redistribution of the toolkit itself and embedded use. Adopting Slint means
  either making Mathcrab GPL-3.0-only, accepting a non-OSI attribution obligation, or
  buying a commercial licence. That is a project-level licensing decision, not merely a
  dependency choice; it conflicts with the current dual-license workspace.
- **gtk4-rs/relm4** bindings are MIT, but GTK is LGPL-2.1-or-later and adds system
  library/packaging and dynamic-linking requirements on every platform; not a
  Rust-native renderer.
- **Freya/Dioxus** are permissive but alpha/less mature; Dioxus desktop embeds a system
  webview (WRY) and complicates deterministic offline packaging, custom paint hit-testing,
  and PDF parity.

### Feature comparison

Legend: **● strong / ○ adequate / ◐ partial / — absent or unsuitable**.

| Criterion | egui 0.38.1 | iced 0.14.0 | slint 1.19.1 | xilem/masonry/vello 0.5/0.12 | gpui 0.3.0 | gtk4-rs 0.11.5 | Freya 0.6-alpha |
|---|---|---|---|---|---|---|---|
| Licence for this project | ● MIT/Apache | ● MIT | — GPL/attribution | ● Apache | ● Apache | ◐ MIT + LGPL GTK | ● MIT |
| Maturity / stability | ● 0.x but long-lived; 37M downloads; frequent minor releases | ● 0.x since 2019; 0.14 recent; 3.9M dl | ● 1.19 semver 1.x; 3.3M dl | — 0.5 experimental; 16k/29k dl | ◐ 0.3 pre-1.0; 0.8M dl; API churn | ● mature widgets | — 0.6 alpha |
| Accessibility | ● AccessKit built in; web screen reader module | — no AccessKit dependency in 0.14; no upstream screen reader bridge | ● AccessKit default feature | ● AccessKit in Masonry | ● AccessKit re-export; a11y docs | ● AT-SPI/native | ◐ accessibility feature; young |
| Text shaping / CJK | ● Harfrust (0.35+), Skrifa/vello_cpu (0.34+), fontique system fonts (0.37+), emoji/color glyphs, IME fixes | ● cosmic-text (bidi, fallback, shaping; `advanced-shaping` feature), IME added 0.14 | ○ built-in shaping/font fallback; fontique backend optional/experimental | ● Parley 0.14 + Fontique 0.14 | ◐ custom text system (ICU segmenting, fallback, shaped lines) | ● Pango/HarfBuzz (excellent) | ○ Skia/own text stack (less control) |
| Custom painting / free-form canvas | ● `Painter` primitives, galleys, shapes, clipping, `Scene`; no retained widget tree to fight | ○ `canvas` widget + cache/geometry; lives inside Elm view tree | ◐ declarative DSL plus custom path/rendering escape hatches | ● custom widgets + Vello draw APIs; strongest 2D | ● `Canvas`, `PathBuilder`, quads, masks; designed for Zed editor | ◐ Cairo/Snapshot custom widget in GTK | ◐ Skia canvas |
| Input / keyboard / IME | ● raw events, modifiers, IME events, keyboard shortcuts, text-edit hooks | ● keyboard/subscriptions, IME in 0.14; Elm messages | ● input events; IME via winit | ● `ui-events`/winit; IME evolving | ● keymap, IME/platform input handler, menus | ● native GTK input | ○ event layer |
| Clipboard / drag-drop | ● clipboard feature; Copy/Cut/Paste + PasteImage; file hover/drop; X11 primary selection | ○ window clipboard, text_editor copy/cut/paste; file drop limited | ● clipboard + drag-drop in DSL | ○ evolving | ● `ClipboardItem`, file drag paths | ● native | ○ |
| Native + WebAssembly | ● native (X11/Wayland/Windows/macOS/Android) + WASM via eframe (`wgpu` or `glow`; web screen reader) | ● native + wasm (WebGPU/WebGL2/tiny-skia) | ● native + mobile + web | ◐ native strong; web backend exists but Vello/WASM maturity lower | ● native (Metal/DX11/wgpu) + WASM (experimental iOS) | — Linux-native; other OS + WASM impractical | ○ web feature, early |
| Compile times / dependency weight | ○ egui+eframe+wgpu is a medium build; `glow` variant smaller; measure | ○ iced + wgpu + cosmic-text + lyon is heavier; CPU tiny-skia option | ○ macro/codegen + renderer choice; skia heavy | ○ Vello/wgpu + Parley heavy; Rust 1.96+ | ◐ 77 direct deps + platform graphics; heaviest, no MSRV | ● Cargo side small but system GTK libs needed | ○ Skia/GPU heavy |
| Native look & feel | — custom-drawn theme; native window chrome; native dialogs via rfd | — custom-drawn | ○ custom-drawn but platform styles available | — custom-drawn | — custom-drawn | ● native GTK widgets | — custom-drawn |
| Maths editor fit | ● immediate raw input + custom paint is a natural fit for box hit-testing | ○ possible via canvas, more indirection through message/view | — declarative layout awkward for arbitrary equation boxes | ● possible with custom widget; API still moving | ● possible via canvas; churn risk | ○ native widget/canvas hybrid possible | — immature |

### Per-candidate notes

**egui / eframe 0.38.1.** The pragmatic winner for this app. Since 0.34 egui's `epaint`
draws glyphs through Skrifa + `vello_cpu`; 0.35 switched shaping to Harfrust; 0.37 added
system-font discovery through `fontique`, color emoji/glyph rasterization and an
accessibility-tree inspection protocol; 0.38 added `egui::EmbeddedView` and more theme
hooks. AccessKit support is now unconditional in egui (the old feature was removed in
0.34) and `eframe` enables `accesskit`, `clipboard`, `system_fonts`, `wgpu`, Wayland/X11
and web support by default. The immediate-mode model maps well to a worksheet canvas:
all page/equation drawing and hit-testing is explicit in one pass over document state,
without a retained widget tree adding layout constraints. `egui_kittest` provides
headless widget tests and snapshot/accessibility-tree queries. Downsides: egui's API is
still 0.x and breaks in minor releases (pin the version in the app manifest and upgrade
deliberately); its look is custom rather than native; MSRV 1.95 requires a workspace MSRV
decision; and its screen-reader story for a custom-painted canvas still depends on us
exposing per-region AccessKit nodes.

**iced 0.14.0.** Strong, well-documented Elm-style framework with a recent 0.14 release
(IME input method support, reactive rendering, testing and time-travel debugging, canvas
and shader widgets, cosmic-text shaping with `advanced-shaping`). It is a credible second
choice for a form-heavy desktop app. It loses on two things that matter here:
accessibility — no AccessKit dependency in `iced`, `iced_graphics`, `iced_core`,
`iced_winit` or `iced_renderer` 0.14.0, and no built-in screen-reader bridge (only
third-party forks exist) — and the retained Elm view/message indirection for a free-form
equation canvas, where egui's raw pointer/keyboard stream is a simpler fit. Its compile
footprint (wgpu + cosmic-text + lyon) is also heavier than needed for a 2D document app.

**slint 1.19.1.** Mature 1.x semantics, AccessKit, multi-platform and renderer choice
(including a Vello renderer feature in 1.19), and a pleasant declarative authoring model.
It is rejected as the foundation because of licence incompatibility with the workspace's
dual MIT/Apache distribution (GPL-3.0 or royalty-free-with-attribution/commercial), and
secondarily because a declarative UI DSL is an awkward fit for arbitrary, precisely
positioned equation boxes and custom caret/hit-testing compared with direct painting.

**xilem / masonry / vello (0.5.0 / 0.5.0 / 0.12.1).** Architecturally the closest match
to a math typesetting editor: Parley + Fontique text stack, `kurbo`/`peniko` geometry,
Vello's GPU 2D renderer, AccessKit, retained Masonry widget tree, and an explicit reactive
Xilem layer. It is also the most experimental option shortlisted: pre-1.0 at 0.5,
tiny relative download counts, frequent breaking changes, Linux build prerequisites
(clang, libvulkan-dev or equivalent), and a very new Rust minimum (1.96 in the README,
1.100 in crate metadata). It is a strong future migration target or upstream
collaboration area, not the foundation for Mathcrab's first app milestone. Note that
`mathcrab-render`'s proposed Parley-based text contract lets the app migrate to
Masonry/Vello later without changing the layout engine.

**gpui 0.3.0.** Production-proven as Zed's UI framework and now advertised with native
macOS/Windows/Linux plus browser WASM, AccessKit, a canvas (`Canvas`, `PathBuilder`,
`PaintQuad`, masks), keymaps, menus, clipboard items and file drag paths. It is Apache-2.0
and clearly capable of hosting a custom editor. It loses on stability and integration
risk: it is explicitly pre-1.0 with breaking releases, makes no MSRV guarantee (tracks
latest stable), has 77 direct normal dependencies including platform graphics backends,
and its own README carries `[patch.crates-io]` entries for forks of `calloop`,
`khronos-egl` and `wasm_thread` — a sign that Linux/Web edge cases still require
application-level dependency patches. For a small team building a long-lived app, that is
more maintenance risk than egui 0.38. If egui ever blocks accessibility or WASM needs,
gpui is the first re-evaluation candidate when its 1.0/stability story improves.

**gtk4-rs 0.11.5 / relm4 0.11.0.** Best native look and text shaping on Linux (Pango/
HarfBuzz), mature accessibility via GTK, but it is a bindings layer over a C/LGPL toolkit,
Linux-centric, and poor for Windows/macOS packaging or a future browser build. Rejected
for a cross-platform Rust-first project.

**Freya 0.6.0-alpha.5 / Dioxus 0.8.0-alpha.4.** Both are promising reactive Rust UI
options with permissive licences and growing ecosystems. Freya is still an alpha release
and its text/custom-layout stack is less established than Parley/egui; Dioxus desktop is
webview-based, which makes deterministic custom painting, printing and offline packaging
harder and adds a DOM/JS layer for an editor that is fundamentally a 2D canvas. Not
shortlisted for 0.3; revisit if they stabilise.

**Makepad and Druid.** Makepad's live shader DSL is visually impressive but has a small
ecosystem and irregular crates.io distribution; Druid is unmaintained. Neither is a
foundation choice.

### Decision table

Weighted for Mathcrab's math-editor priorities (1-5 per criterion; weights sum to 100%).
Scores are engineering judgement based on the evidence above, not laboratory benchmarks.

| Criterion | Weight | egui | iced | slint | xilem/masonry | gpui | gtk4/relm4 | freya |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Licence compatibility | 10% | 5 | 5 | 2 | 5 | 5 | 3 | 5 |
| Maturity / API stability | 20% | 5 | 4 | 4 | 2 | 3 | 5 | 1 |
| Custom painting / editor control | 20% | 5 | 4 | 2 | 5 | 5 | 3 | 3 |
| Accessibility | 10% | 4 | 1 | 4 | 5 | 5 | 5 | 3 |
| Text shaping / CJK / IME | 10% | 4 | 5 | 4 | 5 | 4 | 5 | 3 |
| Native + WASM reach | 10% | 5 | 5 | 5 | 4 | 5 | 2 | 4 |
| Ecosystem, docs, testing | 10% | 5 | 4 | 4 | 2 | 3 | 3 | 2 |
| Compile time / dependency weight | 5% | 4 | 3 | 4 | 2 | 2 | 4 | 3 |
| Look & feel / theming | 5% | 4 | 4 | 4 | 4 | 4 | 5 | 3 |
| **Weighted score (out of 5)** | **100%** | **4.70** | **3.95** | **3.50** | **3.80** | **4.10** | **3.85** | **2.80** |

### Recommendation

Adopt **egui 0.38.1 with eframe 0.38.1** as the UI toolkit for `mathcrab-app`. It has
the best combination of permissive licensing, maturity, direct custom-paint/input
control for a math editor, built-in AccessKit accessibility, modern Harfrust/Skrifa/
Fontique text handling and native+WASM reach, without the pre-1.0 integration risk and
heavy dependency surface of gpui or the experimental status of Xilem/Masonry.

Supporting stack (versions are the current releases at 2026-12-16):

| Purpose | Crate / asset | Version | Licence | Why |
|---|---|---|---|---|
| Core UI & rendering | `egui`, `eframe`, `epaint` | 0.38.1 | MIT OR Apache-2.0 | Chosen toolkit; `eframe` supplies windowing, wgpu/glow, clipboard, AccessKit, system fonts, persistence |
| Extra UI helpers (optional) | `egui_extras` | 0.38.1 | MIT OR Apache-2.0 | Tables/inspectors when preferences/diagnostics need them; keep optional |
| Headless UI tests | `egui_kittest` | 0.38.1 (dev-dependency) | MIT OR Apache-2.0 | AccessKit-tree and snapshot testing without a display |
| Text shaping / font runs | `parley`, `fontique` | 0.14.0 | Apache-2.0 OR MIT | Single shaping engine for layout metrics, CJK/bidi, line breaking and PDF glyph runs; shares Fontique discovery with eframe's system-font provider |
| Native file dialogs | `rfd` | 0.18.0 | MIT | Native dialogs on Linux (including XDG portal/Wayland)/Windows/macOS; wasm file support |
| Vector PDF export | `krilla` | 0.8.2 | MIT OR Apache-2.0 | Low-level vector PDF with font embedding/subsetting; uses Skrifa/`subsetter`, matching the rest of the stack; avoids printpdf's LOPDF/Allsorts/azul option sprawl |
| Native printing (optional) | `printers` | 2.3.0 | MIT | Lists printers and prints files on Unix/Windows; PDF temp-file path; fallback to opening the PDF |
| Open exported PDF / files | `open` | 5.4.5 | MIT | Platform "open with default app" fallback |
| App preferences paths | `directories` | 6.0.0 | MIT OR Apache-2.0 | OS config/data dirs for prefs and recovery snapshots |
| Preferences serialization | `serde`, `serde_json` | 1.0 / 1.0.157 | MIT OR Apache-2.0 | Human-readable app preferences only; worksheet format remains RFC 0002's job |
| Optional logging | `tracing`, `tracing-subscriber` | 0.1.45 / current | MIT | Structured logs behind a feature flag; no runtime telemetry |
| WASM build tool | `trunk` (external CLI) | 0.22.2 | MIT OR Apache-2.0 | Build/serve the eframe web target later; not a library dependency |
| Math/UI fonts | STIX Two Math, Inter (or a chosen OFL UI face) | pinned font files | SIL OFL 1.1 | Open math glyph coverage (OPERATOR/MATH-ready) and clean UI text; bundle license notices; verify licences before adding files |

Deliberately not chosen now: `cosmic-text` (iced uses it; maintaining two text stacks
next to egui/Parley is unnecessary), `typst` (heavy general typesetter; mathcrab-render
owns math layout), `printpdf` (use `krilla` directly for a smaller dependency surface;
printpdf 0.13.2 is MIT AND BSD-3-Clause and carries LOPDF/Allsorts/azul dependencies),
`egui_dnd` (nice helper but simple region drag/drop can be implemented on egui's built-in
drag API first; revisit if scope grows), and any external HTML/JS UI framework.

## Architecture

### Layering and ownership

The app is a thin, replaceable shell around toolkit-independent crates. Only the app
depends on egui/eframe.

```text
                         mathcrab-app (egui/eframe, rfd, parley, krilla)
             ┌───────────────────┬──────────────────────┬────────────────────┐
             ▼                   ▼                      ▼                    ▼
       app/domain          app/view              app/platform         app/pdf
   state, editor buffer,  egui page canvas,     dialogs, clipboard,  krilla painter,
   history, eval graph    painters, panels       prefs, print/open    page export
             │                   │                      │
             ├───────────────┬───┴──────────┐           │
             ▼               ▼              ▼           │
     mathcrab-render   mathcrab-document  mathcrab-parser
      (layout boxes,    (Worksheet,         (linear text -> AST)
       no GUI deps)      regions, .mcrab)
             │               │              │
             └───────────────┴──────┬───────┘
                                    ▼
                              mathcrab-core
                                    │
                                    ▼
                              mathcrab-units
```

Dependency direction is acyclic:

- `mathcrab-units` → no workspace deps.
- `mathcrab-core` → `mathcrab-units`.
- `mathcrab-parser` → `mathcrab-core`.
- `mathcrab-document` → `mathcrab-core` (and future RFC 0002 format code; no GUI deps).
- `mathcrab-render` → `mathcrab-core` only; **must not** depend on egui/eframe,
  winit, wgpu or Parley directly. It defines the layout tree and a `TextShaper` trait
  boundary that the app implements.
- `mathcrab-app` → `mathcrab-render`, `mathcrab-document`, `mathcrab-parser`,
  `mathcrab-core` (already listed; add parser explicitly in the app WP) plus the
  UI/export/platform crates above.

`mathcrab-cli` remains independent of the app and UI crates.

### Persistent model versus runtime state

`mathcrab-document::Worksheet` is the persistent source of truth for the document
(regions, positions, kinds, reading order). Runtime data (parse status, layout boxes,
evaluation cache, selection, diagnostics) is a sidecar keyed by region id so that:

- `.mcrab` serialisation never sees caches or transient edit state;
- undo/redo operates on document changes, not on derived data;
- closing/reloading a document cleanly discards derived state.

The app keeps derived state in a `RuntimeStore` and responds to explicit region
revisions. A region's runtime entry is created lazily and dropped when the region is
removed. `RegionId` is currently `u64` in `mathcrab-document`; the app may wrap it in a
local newtype for type safety, but does not change the document public API here.

Concrete state model:

```rust
use std::collections::HashMap;
use std::path::PathBuf;
use mathcrab_core::Statement;
use mathcrab_document::Worksheet;
use mathcrab_parser::ParseError;

pub type RegionId = u64;

#[derive(Debug, Clone)]
pub enum ParseState {
    Empty,
    Valid(Statement),
    Invalid(ParseError),
}

#[derive(Debug, Clone)]
pub enum EvalState {
    NotRun,
    Fresh(mathcrab_core::Quantity),
    Failed(mathcrab_core::EvalError),
    Stale,
}

#[derive(Debug, Clone)]
pub struct RegionRuntime {
    pub source_revision: u64,
    pub layout_revision: u64,
    pub parse: ParseState,
    pub eval: EvalState,
}

impl Default for RegionRuntime {
    fn default() -> Self {
        Self {
            source_revision: 0,
            layout_revision: 0,
            parse: ParseState::Empty,
            eval: EvalState::NotRun,
        }
    }
}

#[derive(Debug, Default)]
pub struct RuntimeStore {
    pub regions: HashMap<RegionId, RegionRuntime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Selection {
    pub anchor: usize,
    pub focus: usize,
}

#[derive(Debug, Clone)]
pub struct EditorSession {
    pub region: Option<RegionId>,
    pub selection: Selection,
    pub preedit: Option<(std::ops::Range<usize>, String)>,
    pub composing: bool,
}

impl Default for EditorSession {
    fn default() -> Self {
        Self {
            region: None,
            selection: Selection::default(),
            preedit: None,
            composing: false,
        }
    }
}

#[derive(Debug)]
pub struct DocumentState {
    pub path: Option<PathBuf>,
    pub worksheet: Worksheet,
    pub dirty: bool,
    pub runtime: RuntimeStore,
    pub editor: EditorSession,
    pub revision: u64,
}

#[derive(Debug, Default)]
pub struct AppState {
    pub documents: Vec<DocumentState>,
    pub active_document: Option<usize>,
    pub zoom: f32,
    pub pan: (f32, f32),
    pub show_grid: bool,
}
```

`AppState` also holds preferences, recent files, open dialogs and background-job
channels once the app WP is implemented; document undo/redo history lives in the
per-document `History` defined under "Undo/redo" below. For clarity of this RFC, the
sketch stops at the layout above; the implementation may split it into `DocumentState`
and a UI shell struct, but must keep domain state free of egui types.

### Message/command flow

The egui layer is only an adapter. Every frame:

1. egui collects raw input events (pointer, wheel, keyboard, IME, dropped files).
2. `app/view` translates events into domain `Command`s (select region, insert text,
   insert template, drag region, undo, redo, save, export, ...).
3. `app/domain` applies commands to `AppState`/`DocumentState`, producing a list of
   `Effect`s (recalculate, save, export PDF, open dialog, request repaint).
4. The render layer builds/uses cached layout boxes for dirty regions and paints the
   viewport.
5. Effects that need I/O or long evaluation run on background threads; completion sends
   a message back with the document revision/generation, and the UI applies only
   non-stale results.

For testability, the command application function has no egui dependency:

```rust
pub type RegionId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Selection {
    pub anchor: usize,
    pub focus: usize,
}

pub enum AppCommand {
    InsertText { region: RegionId, at: usize, text: String },
    DeleteSelection { region: RegionId, selection: Selection },
    InsertTemplate { region: RegionId, template: TemplateKind, selection: Selection },
    MoveRegion { region: RegionId, to: mathcrab_document::Position },
    Undo,
    Redo,
    Save,
    ExportPdf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateKind {
    Fraction,
    Power,
    SquareRoot,
    Parentheses,
}

pub enum Effect {
    Recalculate { regions: Vec<RegionId>, generation: u64 },
    Save { path: Option<std::path::PathBuf> },
    ExportPdf { path: std::path::PathBuf },
    RequestRepaint,
}
```

The implementation of `apply_command` lives in `app/domain`, not in an egui widget.
`mathcrab-app` remains a binary crate for now; if headless tests need library access from
integration tests, the app WP can add `src/lib.rs` and keep `src/main.rs` as the launcher.

### Math editor: WYSIWYG vs text-first

Three possible interaction models were evaluated:

| Model | Description | Pros | Cons |
|---|---|---|---|
| **A. Text-first line editor** | Edit the linear expression (`F := 3 kg * 9.81 m/s^2`) in a mono/proportional text box; evaluate and show a separate result, with optional typeset preview | Trivial caret/selection/clipboard/IME; parser reuse; robust | Not a Mathcad-style worksheet feel; caret does not live inside fraction/radical boxes |
| **B. Text-model with typeset-in-place rendering** *(recommended)* | Source of truth is an editable linear text buffer; the region is drawn as typeset math by `mathcrab-render`; caret/selection are painted in the typeset layout via source-span mapping; templates insert linear syntax and placeholders; click hit-tests layout boxes back to source spans | Text editing semantics stay simple and native; rendered output is WYSIWYG; clipboard/copy/paste is plain linear text; parser and layout remain the only semantic layers | Needs reliable source-span mapping and hit-testing; full structural selection (select a whole fraction/radical box) is limited initially |
| **C. Direct structural WYSIWYG** | The document tree itself is the edit model; caret moves between slots in a box tree; linear text is only export/paste | Closest to Mathcad's expression editor; structural operations natural | Large interaction complexity (placeholders, selection units, split/join, IME, copy semantics, error recovery); high implementation risk before layout engine exists |

**Recommendation: Model B for M1-M2, with Model C's structural navigation added
incrementally in M4.** This gives a Mathcad-like visual worksheet immediately while
keeping the editor's text semantics predictable and testable. The document stores the
linear math source (as decided by RFC 0002; if it stores only AST, the editor keeps the
source in the app until format alignment — see Open Questions). `mathcrab-parser`
remains the single parser for text; `mathcrab-render` receives the AST and produces the
layout tree; the app maintains source-range metadata attached to tokens and boxes.

Concrete edit-buffer contract:

```rust
use mathcrab_core::Statement;
use mathcrab_parser::{parse_statement, ParseError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preedit {
    pub range: std::ops::Range<usize>,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct MathEditBuffer {
    pub source: String,
    pub caret: usize,
    pub anchor: usize,
    pub preedit: Option<Preedit>,
    pub parse: Result<Statement, ParseError>,
}

impl MathEditBuffer {
    pub fn new(source: String) -> Self {
        let parse = parse_statement(&source);
        Self { source, caret: 0, anchor: 0, preedit: None, parse }
    }

    pub fn replace_range(&mut self, range: std::ops::Range<usize>, replacement: &str) {
        if !self.source.is_char_boundary(range.start) || !self.source.is_char_boundary(range.end) {
            return;
        }
        self.source.replace_range(range.clone(), replacement);
        self.caret = range.start + replacement.len();
        self.anchor = self.caret;
        self.parse = parse_statement(&self.source);
    }
}
```

(Implementation will handle validation/clamping, grapheme boundaries, coalescing and
IME commits around this skeleton; the important invariant is that the buffer's source
string and parse result are updated together and that all indices are UTF-8 byte
offsets validated at boundaries.)

Editing details:

- **Caret/selection model**: anchor/focus byte offsets; visual selection is derived by
  mapping source ranges through the layout tree. When the layout tree is absent (parse
  error), the fallback is a simple source text line layout for the same span.
- **Hit testing**: `mathcrab-render` boxes carry source spans for glyph runs and
  structural nodes. `app/view` converts pointer position to document-space points,
  descends the layout tree (bounded by a max depth), picks the nearest glyph/boundary,
  and returns a byte offset. Selection drag uses the same mapping at each pointer move.
- **Caret painting**: a vertical line at the layout position of a byte boundary; for
  stranded boundaries (e.g., inside `^` or around delimiters) place at the nearest
  source-mapped glyph edge. Blink is optional and disabled under reduce-motion.
- **Templates**: implemented as transformations over the source range, not as secret
  AST mutation. Examples for current/planned parser syntax:
  - Fraction over selection `a` and cursor: insert `(a)/(` then leave cursor before `)`
    or, if empty selection, `()/()` with caret in numerator.
  - Power: wrap selection as `(a)^()` and put caret in exponent.
  - Square root: `sqrt(a)` (available after parser built-in function support lands;
    hide template until parser accepts it) or a parenthesis fallback before then.
  - Parentheses: wrap selection in `(...)`.
  Each template records a single `ChangeTransaction`.
- **Errors**: `parse_statement` errors carry a byte position; the editor highlights that
  source span in the text fallback and, when possible, the mapped layout box. A stale
  result badge appears on the region until the next valid parse evaluates.
- **IME**: `egui::Event::Ime` preedit is shown at the caret with underline; source is not
  parsed until the composition commits; Esc cancels preedit without changing source.
- **Clipboard**: Copy copies selected source slice (UTF-8) as plain text; Cut additionally
  deletes via a transaction; Paste replaces selection with clipboard text. Pasting
  multiline/malformed text is allowed into the buffer and produces a parser diagnostic;
  it never panics or bypasses validation. Copying rendered output is a later
  `COULD` item.

### Rendering bridge to `mathcrab-render`

WP-04 owns the exact names and algorithms of the box-layout tree. RFC 0003 requires the
following **contract properties** so the app can paint and hit-test without depending on
math typesetting internals:

1. **Coordinate space**: layout in document points (`1 pt = 1/72 in`, `f32`) with origin
   at the region's top-left; each box has `width`, `height`, and baseline/ascent/descent
   metrics where relevant. Layout does not depend on zoom or screen DPI; `app/view`
   applies `screen = page_origin + (doc_pt * zoom + pan) * pixels_per_point`.
2. **Deterministic tree**: `LayoutBox` variants for row/horizontal, fraction, superscript/
   subscript, radical, matrix, delimiter/parentheses, glyph/text run, rule/space; every
   node can report its bounding rectangle and baseline. Text runs carry original
   `source: Option<Range<usize>>` spans where produced from parsed source.
3. **No GUI deps**: `mathcrab-render` uses a `TextShaper`/metrics trait implemented by
   the app adapter (with a mock metrics implementation for deterministic tests). The
   trait returns shaped run metrics and advances for a given text/style/font size,
   enough for layout; shaping details (font handle, glyph ids) stay in the app-side
   implementation so the renderer doesn't link a specific text stack.
4. **Display list conversion**: a toolkit-free function in the render crate (or app
   adapter initially) flattens a laid-out region into draw primitives ordered
   back-to-front:

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DrawOp {
    TextRun {
        origin: Point,
        baseline: f32,
        text: String,
        font_size: f32,
        italic: bool,
        bold: bool,
        source: Option<std::ops::Range<usize>>,
    },
    Rule {
        rect: Rect,
    },
    Line {
        from: Point,
        to: Point,
        width: f32,
    },
    Polyline {
        points: Vec<Point>,
        closed: bool,
        width: f32,
    },
}
```

  (Spelling/naming may be refined by WP-04; the required data is origin/baseline,
  styled text runs with source ranges, rules, line/polyline geometry and source-mapped
  selection rectangles. Colors are applied by the app from theme + semantic role so one
  layout works for screen, dark mode and PDF.)

5. **Hit-testing helpers**: `mathcrab-render` exposes either tree traversal helpers or a
   `hit_test(layout, point) -> Hit` returning region-local source offset/boundary and the
   corresponding caret rect; the app wraps this with zoom/scroll transforms. This keeps
   caret geometry identical between screen and PDF and avoids duplicating layout logic in
   the egui painter.
6. **Selection geometry**: render returns selection rectangles for a source range (or the
   app walks `DrawOp::TextRun.source` spans); multi-line selection produces multiple
   rects. The editor's highlight uses these rects, not kerning guesses.

Screen painter (`app/view/egui_math.rs`):

- The page canvas is an `egui::Scene` or `ScrollArea`-hosted `Ui` with a fixed
  document-space coordinate transform; allocate a `Rect` for the page/worksheet.
- Draw page background/borders and regions through `egui::Painter`. For each `DrawOp`:
  `Rule` → `painter.rect_filled`; `Line`/`Polyline` → `Shape::line_segment`/
  `Shape::line` (or `PathShape`); `TextRun` → layout with egui's `Fonts` (same bundled/
  system font selection, font size in logical points scaled to physical pixels) and
  paint via `Painter::galley` at the run origin adjusted for baseline/ascent, or via
  `Painter::text` for single-line runs. Avoid per-glyph painting; let egui shape and
  rasterize the run at high DPI.
- Clip to the visible viewport rect and cull operations outside it (binary/search over
  sorted region rects plus viewport-rect intersection).
- Draw selection/caret/error overlays after the document layer, clipped to the page.
- Use `egui::Sense::click_and_drag()` on the canvas for region/caret interaction; consume
  pointer events in one place so region drag and text selection cannot conflict.
- Snap hairline rules to physical pixels (`round_to_pixel`) only at paint time so layout
  stays resolution-independent.

**Shaping consistency**: `app/text` provides the single text engine boundary:
Parley/Fontique 0.14 for shaping, line breaking and glyph run data (used by layout
metrics, text regions and PDF), while egui uses Harfrust/Skrifa over the same font bytes
for painting UI and math runs. Because both shape with the same font files and
parameters, run advances should match; guard with a test comparing Parley advances to
egui galley widths for bundled fonts at multiple sizes (tolerance `<= 0.01 em` per run).
If a discrepancy appears, the layout box's run is painted at Parley's exact pen positions
or the text stack is adjusted before release; never ship PDF and screen layouts from
independently calibrated metrics. This is listed as a risk with mitigation below.

### Text regions

Text regions are laid out by the same `TextShaper` boundary (Parley line layout) into
wrapped lines with style spans, or initially as a simple single-style paragraph with
wrapping. Their draw ops (`TextRun` per line) feed the same painter; selection/caret
geometry uses the same source-range mapping. Plain-text regions can use a lightweight
multiline edit buffer sharing the math editor's history and clipboard code; avoid mixing
`egui::TextEdit`'s internal undo with app-level undo (see Undo/redo). Rich inline text
styles and inline math inside paragraphs are a later milestone.

### Evaluation and incremental recalculation

Reuse `mathcrab-core::Environment`/evaluation semantics; do not create a second
evaluator. `mathcrab-app` owns only the dependency graph, scheduling, caching and
diagnostics.

Model:

- **Reading order** is `Worksheet::in_reading_order()` (top-to-bottom, then left-to-right)
  per `mathcrab-document`. Moving a region changes reading order and can change name
  resolution.
- **Static name resolution**: walk regions in reading order. Each `Statement::Define`
  introduces/overwrites a symbol binding at its region; each `Statement::Evaluate`/AST
  identifier resolves to the most recent preceding definition in reading order (current
  `Environment::exec` semantics). Unresolved identifiers are diagnosed at evaluation.
  (If RFC 0001 changes scoping/redefinition rules, this resolver follows it; the graph
  shape is independent of the exact rules.)
- **Graph nodes** are regions. Directed edges go from a defining region to each region
  that uses its binding. Because bindings can only refer to earlier regions, the graph
  is acyclic; a cycle detector still runs defensively when loading external/AST data and
  reports an error instead of looping.
- **Caches**: `RegionRuntime.eval` holds the last `Fresh` `Quantity`/value or `Failed`
  error keyed by `source_revision`; `layout` cache holds `Arc<Layout>` keyed by
  `(revision, style_revision, wrap_width_bucket)`. `RegionRuntime.layout_revision` and
  `source_revision` make stale checks O(1).

Types for the evaluator boundary:

```rust
use std::collections::{HashMap, HashSet};
use mathcrab_core::{EvalError, Quantity};

pub type RegionId = u64;

#[derive(Debug, Clone)]
pub struct RegionResult {
    pub source_revision: u64,
    pub result: Result<Quantity, EvalError>,
    pub uses: Vec<String>,
    pub defines: Vec<String>,
}

#[derive(Debug, Default)]
pub struct DependencyIndex {
    pub by_region: HashMap<RegionId, RegionResult>,
    pub dependents: HashMap<RegionId, HashSet<RegionId>>,
    pub bindings: HashMap<String, RegionId>,
}
```

(As RFC 0001 lands, `Quantity` becomes the accepted `Value` type; the app uses the
public core API rather than duplicating value logic.)

Algorithm on an AST-changing edit of region `R`:

1. Parse the new source. If invalid, keep the last valid AST for display as stale/error
   and do not change the dependency graph; evaluation of downstream regions remains
   based on the last valid binding until parse succeeds (show stale badges). If valid
   and equal to the old AST, only source/layout revision changes; no evaluation needed.
2. Replace `R`'s AST. Recompute static name resolution from `R` onward only where a
   defined/referenced symbol in `R` (or redefinition order) can differ. Build the new
   `dirty` set: `R`, its transitive dependents, and any regions whose binding resolution
   changed.
3. If the worksheet was reordered (move), added, or deleted, recompute resolution from
   the earliest affected reading-order index; mark regions with changed resolved bindings
   and their transitive dependents dirty.
4. If `dirty.len() <= 128` and estimated eval time is below threshold, evaluate
   synchronously in reading order using cached results for clean dependencies; otherwise
   spawn a bounded background job with `(document_generation, dirty_set)`.
5. For each region in reading order: evaluate its AST with values from resolved binding
   regions (or run the core `Environment` over a reconstructed prefix for exact
   semantics—choose one implementation and test it against `Environment`). Store
   `RegionResult`. When a result changes (or an error state changes), add its dependents
   to the dirty set and continue; unchanged results let downstream regions keep cached
   outputs when they only depend on unchanged values (optional optimization; correctness
   first: invalidate transitive dependents conservatively).
6. Publish results only if `document_generation` still matches; otherwise discard and
   let the next edit's job win. `ctx.request_repaint()` wakes egui when a background job
   finishes.
7. Errors are attached to the region (`EvalState::Failed`) and rendered inline; they do
   not stop unrelated evaluations, and an invalid prefix only affects regions that
   depend on its bindings. Unresolved names report `EvalError::UndefinedVariable`.

Complexity: static resolution is O(regions + references); invalidation is O(affected
edges); evaluation is proportional to the dirty set unless a full recompute fallback is
triggered. Full recompute is bounded by region count and is always the fallback if the
graph or caches look inconsistent (e.g., revision mismatch). Malformed input never
reaches unbounded recursion: parser/evaluator recursion is bounded in core/parser work
packages; the app's graph walks use an explicit stack and cap nested structures.

Debounce: text input marks the document dirty and schedules evaluation after 75 ms idle
(timer driven by `request_repaint_after` or a small debounce in the event loop); pressing
Enter, leaving the region, or invoking "Calculate" flushes immediately. Layout updates
immediately per keystroke (it is cheap for one region); evaluation follows the debounce.

### Undo/redo

One transaction stack per document, owned by the app. Changes are coarse enough to be
meaningful but small enough to invert deterministically:

```rust
use mathcrab_document::{Position, RegionKind};

pub type RegionId = u64;
pub type SourceRange = std::ops::Range<usize>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Selection {
    pub anchor: usize,
    pub focus: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone)]
pub enum Change {
    InsertText {
        region: RegionId,
        at: usize,
        text: String,
    },
    DeleteText {
        region: RegionId,
        at: usize,
        text: String,
    },
    InsertRegion {
        region: RegionId,
        index: usize,
        pos: Position,
        kind: RegionKind,
    },
    RemoveRegion {
        region: RegionId,
        index: usize,
        pos: Position,
        kind: RegionKind,
    },
    MoveRegion {
        region: RegionId,
        from: Position,
        to: Position,
    },
    ResizeRegion {
        region: RegionId,
        from: Size,
        to: Size,
    },
    ReplaceSource {
        region: RegionId,
        before: String,
        after: String,
    },
}

#[derive(Debug, Clone)]
pub struct ChangeTransaction {
    pub label: String,
    pub changes: Vec<Change>,
    pub selection_before: Selection,
    pub selection_after: Selection,
}

#[derive(Debug, Default)]
pub struct History {
    undo: Vec<ChangeTransaction>,
    redo: Vec<ChangeTransaction>,
    max_entries: usize,
}

impl History {
    pub fn new(max_entries: usize) -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), max_entries: max_entries.max(1) }
    }

    pub fn record(&mut self, tx: ChangeTransaction) {
        self.undo.push(tx);
        if self.undo.len() > self.max_entries {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn undo(&mut self) -> Option<ChangeTransaction> {
        let tx = self.undo.pop()?;
        self.redo.push(tx.clone());
        Some(tx)
    }

    pub fn redo(&mut self) -> Option<ChangeTransaction> {
        let tx = self.redo.pop()?;
        self.undo.push(tx.clone());
        Some(tx)
    }
}
```

Implementation rules:

- `apply_change(doc, change)` and `revert_change(doc, change)` are pure functions over
  the document + runtime invalidation; undo pops a transaction and applies `changes` in
  reverse with inverted operations. Focus/selection are restored from `selection_before`
  / `selection_after`.
- Coalesce consecutive single-character `InsertText` at the same caret in the same
  region if the gap is under 500 ms and no structural command intervened; break
  coalescing on caret move, region switch, save, or IME commit boundary as appropriate.
- Template insertion (`ReplaceSource` or structured insert+delete) is one transaction.
  Drag/resize records `MoveRegion`/`ResizeRegion` once on pointer release; the live drag
  mutates the document directly with a temporary "in-progress" flag so no history entry
  is created per mouse move.
- Bound total history memory: besides `max_entries`, track approximate byte weight of
  transaction payloads and drop oldest entries when over `64 MiB` (large paste test).
- Never record derived state changes (evaluation results, layout caches, selection-only
  changes) in history; selecting text alone does not create an undo entry.
- For text regions, either share the same `MathEditBuffer`-style custom widget or wrap
  egui's `TextEdit` such that its internal undo is not used: on each frame's committed
  text change, emit a single `ReplaceSource`/text delta into app history. Prefer the
  shared custom multiline buffer by M4 to avoid dual undo stacks and inconsistent
  shortcut handling.

### File dialogs, preferences, printing and PDF

**File dialogs and I/O** (`app/platform/fs.rs`):

- Native: `rfd 0.18.0` `FileDialog::new().add_filter("Mathcrab worksheet", &["mcrab"])`
  for Open/Save/Export; use async or non-blocking dialogs where possible so the egui
  frame loop does not stall. `rfd` features: default native backend on Linux uses GTK or
  XDG portal (`wayland`/`xdg-portal` features chosen in the app manifest; verify the
  selected backend against CI/distribution; XDG portal recommended for Flatpak/Ubuntu).
- Web (M5): `rfd`'s wasm file input for open; for save/download, create a Blob URL from
  bytes with `web-sys`/`wasm-bindgen` (already transitive via eframe) and trigger a
  download; keep this behind `#[cfg(target_arch = "wasm32")]` in `app/platform`.
- Save atomically: write to a sibling temp file and rename over target; report clear
  error dialogs/banners for permission failures; never truncate the original before the
  new file is fully written. Autosave writes to the app-data recovery path, not the
  user's file.
- Document parse/validation errors from `mathcrab-document` are shown with path and
  details, and leave the previously open document intact.

**Preferences** (`app/platform/prefs.rs`):

- `serde` struct serialized as JSON to `directories::ProjectDirs::from("org", "Mathcrab",
  "Mathcrab")` config dir; fields: theme (`System`/`Light`/`Dark`), page size/orientation,
  margins, zoom, recent files (bounded to 10, existing paths only), autosave toggle,
  font scale, last directory. Unknown fields ignored; corrupt file backed up and
  defaults used. No secrets stored.

**PDF export** (`app/pdf`):

- Render the same layout trees through `DrawOp` to a PDF painter backed by `krilla
  0.8.2`. For each page: page size (points), margins, background/regions in reading
  order, text runs as real PDF text using the same font data/glyph runs (subset and
  embed via krilla's Skrifa/subsetter integration, with ToUnicode mapping tested), rules/
  lines/polylines as vector paths. No rasterized page image as the primary path.
- Fonts: bundle open-licensed fonts (STIX Two Math + UI font) and embed only used
  subsets; include font licence notices; if a system font is used for a glyph, ensure
  embedding is legally allowed (system fonts often are; restrict PDF export fallback to
  bundled fonts or fonts whose embedding permissions permit it, and test missing glyph
  handling). Keep a deterministic test that exports a synthetic worksheet and inspects
  PDF structure/page count/fonts with a minimal parser rather than brittle byte
  equality.
- PDF export options: current page / all pages; page setup from document/preferences;
  output path via save dialog; progress only for large worksheets; errors reported
  without partial/corrupt file left behind (write temp then rename).
- Print: generate a temporary PDF through the same exporter, then print with
  `printers 2.3.0` on Unix/Windows (`printers::print_file`-style API) or platform
  equivalent; if no printer is available or printing fails, fall back to opening the
  PDF with `open 5.4.5` and show the temp path. On WASM, expose PDF download and browser
  print of the generated/preview output rather than OS printer enumeration. M1 can ship
  PDF export before native print plumbing; the requirement is that Print never bypasses
  the PDF path and never blocks the UI irretrievably.

### Accessibility and look/feel

- egui/eframe's built-in AccessKit integration emits the widget tree; custom-painted
  page content must add explicit accessibility child nodes per region (implement
  `Widget`/`Ui` AccessKit node or use egui's labelled response APIs). Each math region
  exposes its linear source and result/error as an accessible name/value; text regions
  expose their text; focus follows region/tab order; screen reader announcements on
  result/error change are a `SHOULD`.
- Provide a keyboard-first path: Tab/Shift+Tab region navigation, Enter to edit, Esc to
  leave edit, F2 rename? (rename not in scope; avoid unnecessary bindings), Ctrl/Cmd+S,
  O, N, P, Z, Shift+Z/Y, X/C/V, zoom +/-/0, arrow-key caret movement inside regions,
  Alt+Arrow move/resize region. Document shortcuts in the help/menu (menu labels show
  platform modifier).
- Copy/paste uses plain UTF-8 linear source; X11 primary selection via egui 0.37+
  support; file drop via egui raw `dropped_files` opens `.mcrab` or reports unsupported
  files; internal region drag uses egui drag APIs with a bounded drag payload.
- Look/feel: custom theme tokens (colors, radii, spacing, typography) in `app/theme.rs`
  mapped from light/dark system preference; use native window decorations/titlebar via
  eframe/winit defaults; system menus can be added later, but the in-window menu/command
  bar provides all commands from M1. No attempt to clone Mathcad's proprietary visual
  identity; use an original clean worksheet style (page, grid, region highlight, inline
  result). Window/title shows document name and dirty marker.
- Fonts: bundle an OFL math font (STIX Two Math) and UI font; on native use eframe's
  system-font support for CJK/fallback glyphs via Fontique, while always having a
  bundled fallback for deterministic rendering and WASM. Document missing glyphs with a
  visible tofu/replacement and a diagnostics entry; never panic on unknown codepoints.

## Alternatives considered

- **iced 0.14.0** — best non-egui contender for permissive + WASM + shaping; rejected
  mainly for missing upstream accessibility support and less direct canvas/input model.
  If accessibility requirements were dropped and app structure strongly preferred Elm,
  it would be a reasonable second choice; migration would largely touch `app/view`.
- **slint 1.19.1** — rejected for licence incompatibility (GPL/royalty-free attribution
  /commercial) and declarative-DSL mismatch with free-form math editing.
- **xilem/masonry/vello 0.5/0.12** — strongest text/2D architecture but experimental;
  keep as future migration/evaluation path, especially because Parley/Fontique are the
  proposed text contract.
- **gpui 0.3.0** — capable and production-proven in Zed, but pre-1.0 with no MSRV
  guarantee, large dependency/patch surface and platform rough edges; re-evaluate at a
  future stability milestone.
- **gtk4-rs/relm4** — native Linux widgets and Pango shaping, but external LGPL toolkit
  and poor cross-platform/WASM story for Mathcrab.
- **Freya/Dioxus desktop/Makepad/Druid** — immature or webview-based or unmaintained;
  not shortlisted for the initial app.

## Compatibility, migration and impact

- **No changes to existing crate public APIs are required by this RFC.** `mathcrab-app`
  gains a set of dependencies and modules in the future app WP. `mathcrab-render`'s
  WP-04 implementation should expose the contract described above (layout boxes,
  source spans, text shaper boundary, draw-op conversion); if WP-04's accepted design
  differs in naming, the app adapter adapts to it without contaminating core crates.
- **Root workspace manifest** (`Cargo.toml`) is coordinator-owned. When the app WP
  starts, it needs:
  - workspace dependency entries for the UI/export crates in this RFC (or app-local
    dependencies if the coordinator prefers minimal root changes);
  - `rust-version` bump from `1.85` to at least `1.96` (required by parley 0.14.0;
    egui 0.38.1 needs 1.95, rfd 0.18.0 needs 1.92). CI already uses `stable`
    (currently 1.100.1); `rust-toolchain.toml` stays `stable`. If preserving 1.85 is a
    hard requirement, the app WP must pin older versions of egui/rfd/parley and re-run
    the comparison; that is not recommended because it forfeits recent shaping/IME/
    accessibility fixes.
- **Licence notices** for bundled OFL fonts need to be added under the app assets
  directory (and a NOTICE/third-party file when packaging). No proprietary assets are
  copied. This is an app-WP/coordinator file change, noted for review not made here.
- **Document format**: app reads/writes via `mathcrab-document`; `.mcrab` schema
  decisions belong to RFC 0002. If RFC 0002 chooses AST-only persistence, the app must
  either derive linear source from the AST (lossy for spans/formatting) or request an
  extension to store source text; recommendation is to persist canonical linear source
  per math region (with optional cached AST not serialized) so editor round-trips are
  lossless. See Open Questions; no format change in this WP.
- **Evaluation migration**: the app drafts against the current `Environment`/`Quantity`
  API but must use RFC 0001's accepted `Value`/error/scoping interfaces when available;
  the dependency graph and scheduler are value-model-agnostic.
- **Parallel work boundaries**: this RFC unblocks future `mathcrab-app` WP(s) (WP-13+
  in `docs/plan.md`). It depends conceptually on WP-04 (#6, render boxes), WP-03 (#5,
  `.mcdx` import), RFC 0002 (#8 worksheet format) and RFC 0001 (#7 value model). None
  of those crates are modified by this WP.
- **WASM future**: keeping `app/domain`, `app/render` adapters and `app/pdf` free of
  platform-only APIs makes the WebAssembly milestone a platform-adapter task rather
  than a rewrite. `eframe` + `wgpu`/`glow` supports WASM; `rfd`/`web-sys` handle browser
  files; Parley/krilla should be checked for wasm32 compilation in the app WP.

## Risks and mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| egui 0.x API churn breaks upgrades | Medium | Pin exact minor in `mathcrab-app/Cargo.toml`; upgrade in dedicated PRs using `egui_kittest` snapshots; keep egui types out of domain/eval/history modules |
| Workspace MSRV jump 1.85 → 1.96 surprises downstream | Medium | Explicit coordinator decision in Open Questions; CI already stable; document real MSRV in README/plan; avoid selecting crates that need newer than 1.96 |
| Immediate-mode repaint/layout cost on large worksheets | Medium | Cache `Arc<Layout>`/draw ops per region revision; viewport culling; only layout dirty regions; request repaint on demand; benchmark 100- and 1000-region sheets and record budgets |
| Parley layout metrics vs egui text painting drift | High (caret/PDF misalignment) | Shared bundled font files and shaping parameters; automated advance-parity tests; paint runs at computed origins; pixel snapshot tests for fractions/scripts/radicals; block release on discrepancies |
| OpenType MATH stretchy glyphs not provided by shaping crates | Medium | WP-04 owns math layout; use Skrifa/font MATH table variant selection where available, or deterministic scaled/glyph-assembled fallback; test radicals/fences; document limitations in WP-04 |
| PDF font embedding/subsetting or glyph mapping defects | Medium | Use Krilla with bundled OFL fonts; test exported PDF page count, text extraction/ToUnicode, embedded font list; keep screen/PDF from same layout; fallback to outlined paths only if text embedding fails and record why |
| Font licensing/availability | Medium | Bundle only OFL/Apache/MIT fonts with notices; do not copy Mathcad fonts; restrict PDF embedding to fonts with permissive embedding metadata; test missing glyphs/CJK via system fallback |
| WASM differences (fonts, file dialogs, printing, threads) | Medium | Platform trait in `app/platform`; bundled fonts for web; browser download/picker; no OS print on web; CI wasm32 `cargo check`; defer full web polish to M5 |
| Custom canvas inaccessible to screen readers | High if ignored | Explicit AccessKit nodes per region/menu/control; accessible labels from linear source + result; test via egui_kittest accessibility tree; keyboard-only smoke script per release |
| Dual undo stacks (egui TextEdit vs app history) | High (data loss/confusion) | Shared edit buffer/transaction path; never rely on widget-internal undo for persisted edits; global shortcuts captured before widgets; tests for undo/redo selection and focus |
| Incremental recalculation stale/incorrect results | High | Versioned results with `source_revision` + document generation; conservative transitive invalidation; full recompute fallback; compare incremental vs full recompute in tests over random edit sequences |
| Background evaluation races with edits/close | Medium | Jobs carry generation/id; discard stale completions; bounded channels and cancellation on document close; UI thread alone mutates `DocumentState` |
| Malformed input / deep nesting causes panic or hang | High | Parser error recovery; bounded recursion/iteration in parser/eval/graph/layout; property/fuzz tests with arbitrary Unicode and deep ASTs; catch_unwind only at top-level boundary as last resort? (avoid requiring unwind; prefer validation) |
| Native print APIs missing/blocked | Low | PDF export is primary; `printers` on Unix/Windows, `open` fallback; show clear dialog; no print call from UI thread without timeout/result handling |
| Dependency footprint/compile time growth | Medium | Feature-gate optional crates; avoid `printpdf` duplication; measure clean/incremental build in app WP; keep app crate separate from default workspace build if needed (coordinator decision) |
| GPU driver/backend failures on Linux/X11/Wayland/old GPUs | Medium | eframe `wgpu` default; document `glow` fallback build feature; test Linux Wayland/X11 on CI smoke where available; never require GPU for headless tests |
| Proprietary asset contamination | Low/legal | Only synthetic fixtures and OFL fonts; review asset PRs; no screenshots copied from Mathcad; CI/license checklist in app PR template |

## Phased milestones (mapped to `docs/plan.md` and roadmap)

Dates are intentionally relative; each milestone is a candidate future work package
(WP-13a, 13b, ...) to be opened as separate issues after this RFC is accepted. Dependencies
refer to existing `docs/plan.md` work packages where applicable.

| Milestone | Scope | Depends on | Exit criteria |
|---|---|---|---|
| **M0 — RFC acceptance & contract alignment** | Accept RFC 0003; coordinate WP-04 box-layout/source-span/TextShaper contract; coordinator decision on MSRV bump and app dependency additions; open app WP issue(s) | This RFC (#9), WP-04 (#6) design, RFC 0002 (#8) direction | RFC accepted; WP-04 issue notes contract alignment; root manifest/MSRV plan agreed; future app issues opened with owned paths `crates/mathcrab-app/**` |
| **M1 — App shell, page canvas, read-only rendering** | `mathcrab-app` eframe skeleton; open `.mcrab` via `mathcrab-document`; preferences skeleton; page canvas with zoom/pan/high-DPI; render regions from `mathcrab-render` layout boxes through `DrawOp`; headless `egui_kittest` smoke test; CI builds app on Linux/Windows/macOS and wasm32 check | M0; WP-04 layout boxes (#6); RFC 0002 `.mcrab` implementation (WP-12+) or document fixture; WP-03 optional for `.mcdx` | App opens a synthetic `.mcrab` via dialog, displays math/text regions with correct baselines, zooms/pans, no panics; `cargo test --workspace` + headless UI test pass; frame budget baseline recorded |
| **M2 — Math editor & undo/redo** | Linear source editor with live typeset rendering; caret/selection/hit-testing through layout boxes; IME; templates (fraction/power/parentheses; sqrt when parser supports); clipboard; app history/coalescing; inline parse diagnostics; text region basic editing/undo integration | M1; parser builtins from WP-01 (#3) for sqrt; WP-04 span mapping | Create/edit/select/copy/paste a 20-region math worksheet; caret/selection round-trip through fractions/scripts/radicals; undo/redo restores text and selection; fuzz/property tests no panics; accessibility tree labels present |
| **M3 — Evaluation loop & incremental recalculation** | Integrate evaluator + dependency index + debounce/background jobs + stale markers + error attachment + unit display; reading-order re-resolution on move/delete; tests comparing incremental vs full recompute; RFC 0001 value-model integration | M2; WP-09/10/11 (#11–#13) as available; RFC 0001 accepted | Editing a definition updates exactly dependent regions; unrelated caches remain; errors attach to region; large worksheet recalc stays within latency budget; deterministic dependency tests pass |
| **M4 — Worksheet authoring UX** | Text regions with wrapping and styles; region drag/resize/duplicate/z-order/keyboard move; page boundaries/multi-page preview; save/save-as/autosave/recovery/recent files; structural placeholder navigation and enhanced templates; dependency highlighting (optional) | M3; RFC 0002 format implementation; WP-03 `.mcdx` read-only import when available | Author a multi-page worksheet with text+math, move regions across pages, save/reopen losslessly; autosave recovery works; undo covers all region operations; all M1–M3 tests stay green |
| **M5 — Export, print, accessibility and web polish** | Vector PDF via krilla + print path (`printers`/open fallback), page setup; full AccessKit audit; keyboard-only walkthrough; light/dark/reduce-motion; WASM build (trunk) with picker/download/PDF; packaging notes later | M4; krilla/printers integration; WASM adapter work | Export matches screen layout and embeds/subset fonts in test; print or open-PDF fallback works on Linux/Windows/macOS; accessibility checklist passes; wasm32 build runs a demo worksheet and downloads PDF; release smoke tests documented |
| **M6 — Re-evaluation gate (optional, after M2/M3)** | Benchmark egui path (frame times, memory, input latency, a11y, WASM) and decide whether to keep egui or evaluate gpui/Masonry migration; optional plugins (2D plots per roadmap Later) | M2, M3 measurements | Written decision note in app issue; if migration is chosen, only `app/view` and `app/platform` change because domain/render/document are toolkit-free |

Roadmap mapping:

- **0.3 Desktop app** — M1 (toolkit choice applied, page/render shell), M2 (math
  typesetting/WYSIWYG editing), M3/M4 (worksheet editing flows and pages), M5
  (printing/PDF).
- **0.2 Worksheet** — M3 dependency-aware recalculation and region-attached errors
  overlap the roadmap 0.2 items; implementation follows RFC 0002/RFC 0001.
- **Later (WASM, plots)** — M5 provides the WASM baseline; 2D plots would reuse the
  same page-canvas/layout/painter pipeline as a new region kind (separate RFC/WP).

## Open questions

1. **MSRV bump to 1.96?** Recommended default: **yes** when the app WP starts; CI
   already uses stable 1.100.1. (egui/eframe 0.38.1: Rust 1.95; rfd 0.18.0: 1.92;
   parley/fontique 0.14.0: 1.96.) If preserving 1.85 is mandatory, re-scope with pinned
   older versions before implementation.
2. **Is parley/fontique 0.14.0 acceptable as the app-side text shaper?** Recommended:
   **yes**; render keeps the `TextShaper` trait, app implements it with Parley/Fontique
   and aligns with eframe's Fontique provider. If WP-04 prefers a different metrics
   abstraction, keep Parley behind the app adapter.
3. **Canonical math source storage**: should `.mcrab` persist linear source text per
   math region (plus optional cached AST not serialized), or only AST? Recommended:
   **persist linear source text** so editor round-trip, spans and copy/paste are
   lossless; RFC 0002 owns the schema; document API may need a `MathSource` variant or
   source sidecar field in a future document WP. Until then the app keeps source in
   memory and derives it from AST for display.
4. **Direct structural WYSIWYG timing**: start with Model B and add structural selection
   in M4, or invest in Model C earlier? Recommended: **Model B first**; gate Model C on
   stable span-mapped layout and editor tests. Avoid committing to Mathcad-style
   box-tree editing before WP-04's layout API is concrete.
5. **PDF crate: krilla 0.8.2 vs printpdf 0.13.2?** Recommended: **krilla** directly
   (MIT/Apache, Skrifa/subsetter alignment, smaller focused API). If printpdf's higher
   level API saves significant work in M5, allow a follow-up RFC/issue note.
6. **Native printing scope**: full OS print dialog integration vs temp PDF + `printers`
   or open-in-viewer fallback. Recommended: **PDF export + `printers` when available +
   `open` fallback**; evaluate per-OS print dialogs only if users need printer options.
7. **Bundled font set**: STIX Two Math + Inter as proposed, or another OFL set/subset?
   Recommended: **STIX Two Math + Inter** (verify licenses and glyph coverage for
   Mathcrab's symbols before adding); keep additive OFL fallback for CJK on web only if
   needed. Do not copy proprietary fonts.
8. **Text regions initial richness**: plain paragraphs with wrap/bold/italic vs
   rich-text runs. Recommended: **plain text + wrap + bold/italic span** in M4; inline
   math inside paragraphs deferred to a follow-up.
9. **Workspace membership/build inclusion**: should `mathcrab-app` remain in default
   `default-members` (currently `["crates/mathcrab-cli", "crates/mathcrab-app"]`) once
   GUI deps are added? Recommended: keep in workspace, but evaluate CI/build time;
   coordinator decides whether default-members should be CLI-only to keep headless
   workflows fast (requires root manifest change, not this WP).
10. **Accessibility depth for math**: region-level AccessKit label is the M5 MUST;
    MathML/spoken math generation is future research. Recommended: region-level label
    plus linear source fallback for now; track MathML export separately.

## Decision

Accepted on 2026-12-21 by @LPuehringerStudent in [#22](https://github.com/LPuehringerStudent/Mathcrab/issues/22): adopt **egui 0.38.1 + eframe 0.38.1** with **rfd 0.18.0**, **krilla 0.8.2**, **directories 6.0.0**, **serde/serde_json** (for preferences), and **egui_kittest 0.38.1** for headless tests; approve the workspace MSRV bump to **1.96** and the policy of preferring latest compatible crates with `Cargo.lock` committed. Keep `mathcrab-render`, `mathcrab-document`, and the evaluator toolkit-independent, and use the linear-source text model with live typeset rendering (Model B) first; structural WYSIWYG editing and browser/WASM polish remain deferred.

The text-shaping caveat raised in the issue was resolved by dropping the direct `parley`/`fontique` dependency: egui's own text layer and system-font provider handle on-screen text, while the deterministic layout/text geometry drives hit-testing and export; PDF export uses bundled **Liberation Sans** Regular/Italic/Bold faces (SIL OFL 1.1) instead of the originally proposed STIX Two Math + Inter, so export needs no system font lookup. Native printing uses isolated OS hooks in `platform.rs` (`lp` on Unix/macOS, the Windows print shell verb, and `open`/`xdg-open`/shell open fallback) instead of the `printers` crate; PDF export is the primary path. M1–M5b were implemented and merged in `dff687c`; optional M6 benchmarking and remaining web polish stay future work.
