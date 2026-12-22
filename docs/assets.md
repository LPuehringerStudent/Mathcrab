# Visual identity & asset plan

Mathcrab gets its **own** look. It should be recognisably a worksheet calculator, but not
a 1:1 copy of Mathcad Prime, and somewhat more modern: flat, consistent, light/dark-aware.
This document lists every kind of visual asset the app needs, what Mathcad ships for the
same purpose (as a *checklist*, not a template), and the status of our replacement.

Related: [RFC 0003](rfcs/0003-gui-toolkit.md) (toolkit, fonts, theming requirements),
[`roadmap.md`](roadmap.md).

## Ground rules

1. **Consistent native assets.** Author icons and UI graphics cleanly for Mathcrab (SVG
   or code-drawn in egui) using the Mathcad reference inventory below to ensure full
   feature coverage.
2. **Open licences only.** Bundled third-party fonts/icons must be OFL-1.1, Apache-2.0,
   MIT, ISC or CC0/CC-BY, with the licence text shipped next to the files (see
   `crates/mathcrab-app/assets/fonts/LICENSE.txt`). Record the source and licence of every
   third-party asset in the table under [Provenance](#provenance).
3. **Source files are committed.** Icons and logos are authored as SVG (or code-drawn in
   egui); rendered art keeps its `.blend` scene next to the render. Raster
   files (PNG/ICO/ICNS) are build outputs of those sources.
4. **Only the logo is baked into images.** The "Mathcrab" wordmark may be part of the
   art, but version, copyright and status messages are drawn at runtime, so they stay
   translatable and never go stale. One language-neutral image instead of one per locale.
5. **Light and dark.** Every asset must read well on both themes (RFC 0003 requires
   following the system theme). Prefer single-colour icons tinted from the active theme.
6. **Respect reduce-motion.** Any animation must have a static
   fallback when `reduce_motion` is set in preferences.

## Current state (app)

- Toolbar and menu buttons use the vector icon set in `src/icons.rs`: line geometry
  on a 16×16 grid, painted by `src/app/chrome.rs` with the theme's ink and accent.
- The top chrome has three tiers (`Palette` tokens `strip`, `chrome`, `ribbon`): the
  document tab strip, the command bar and the Ribbon.
- Window icon and Wayland/X11 app id are set in `main.rs`; Linux `.desktop` + MIME
  files live in `packaging/linux/` (see `packaging/README.md`).
- There is no splash screen: the worksheet is interactive from the first frame.
  File → About shows the app icon with runtime version and licence text.
- Theme: warm neutral chrome, brand-orange accent for selection, focus, caret,
  links, placeholders, solve-block bands, hovered or open buttons and the hairline
  under the Ribbon tabs (units stay navy, errors red), 6 px widget corners (`apply_display_preferences` / `Palette` in `app.rs`).
- Worksheet: the layout follows Mathcad Prime but the art is ours. Pages are light
  paper with a soft shadow and a fine 12 pt grid inside the margins (stronger every
  inch; Display preferences → "Show page grid"; never exported). Regions have no
  border until hovered or selected; values sit inline after the expression
  (`x² = 9`). Clicking empty page space shows a dashed insertion box on the grid.
- Fonts: Inter Regular for UI chrome; worksheet canvas still uses egui's default face;
  Liberation Sans (Regular/Italic/Bold) for PDF export.

## Inventory & checklist

"Mathcad ref." is what Mathcad Prime 12 ships for the same job (counted from its
`en-US/*.resources.dll` satellites; ~629 files, ~364 distinct icon concepts, ~50 of
which are just a placeholder sunburst or duplicates).

### Branding

| Asset | Mathcad ref. | Mathcrab plan | Status |
|---|---|---|---|
| Logo / wordmark | PTC + Mathcad logos, several sizes | Own mark + "Mathcrab" wordmark, SVG, mono and colour variants | ☐ |
| Splash / loading screen | 720×450 PNG per locale (10×), version + copyright baked in; static, fades after 0.3 s | None: Mathcrab starts fast enough without one | — |
| About dialog art | `mathcad_about_*`, PTC logo | App icon + runtime version/licence text (File → About Mathcrab…) | ☑ |
| App-menu button | 3-state round "Prime" button | Not needed (egui menu bar) unless the shell design calls for it | — |

### Platform icons

| Asset | Mathcad ref. | Mathcrab plan | Status |
|---|---|---|---|
| App icon | `mathcadprime.ico` | SVG master → ICO (Windows), ICNS (macOS), PNG set 16–512 (Linux `hicolor`); set via `ViewportBuilder::with_icon`. Done: `branding/icon/mathcrab.svg` → `build_icons.py` | ☑ |
| Worksheet file icon | `MCDXFile.ico`, `MCTXFile.ico` (template) | `.mcrab` document icon (template icon only if templates are added) | ☐ |
| Linux desktop entry | — | `.desktop` file + MIME type `application/x-mathcrab-worksheet` (`packaging/linux/`) | ☑ |

### UI icons

All icons are **drawn for Mathcrab** (no third-party set) as geometry in
`crates/mathcrab-app/src/icons.rs`. Style rules, so new icons match:

- 16×16 grid, content inside 0.5–15.5; 1.25 stroke. Put straight strokes on `.5`
  coordinates so they stay crisp at 100 % scale.
- Base marks (`i(…)`) use the theme's icon ink.
- **One accent element per icon** (`a(…)`) in brand coral. The accent marks the action
  or object (the plus on "new", the guide on "align").
- No text, so rendering never depends on fonts.
- Must read at 16 px and look right on light and dark backgrounds.

The earlier 24×24 SVG drawings in `assets/icons/` and the splash artwork in
`assets/branding/splash/` are kept as source art; the app no longer loads them.

| Group | Mathcad ref. (concepts) | Source | Status |
|---|---|---|---|
| File & app (new, open, save, print, export PDF, recent, exit) | ~15 | Own | ◐ |
| Edit (undo, redo, cut/copy/paste, delete, find, spell) | ~12 | Own | ◐ |
| Calculation (calculate, auto-calc, stop, approx. equality, options) | ~11 | Own | ◐ |
| Math insertion (math region, text region, definitions `:=`, evaluation, units, functions) | ~25 | Own | ◐ |
| Operator palette (integral, derivative ×4, limit, radical, abs, norm, factorial, nabla, range/step range, vectorize, transpose, matrix row/col/index, complex conjugate, symbolic eval, equation breaks) | 29 | Custom (may render from the math font instead of images) | ☐ |
| Matrices & tables (insert/delete row/column, matrix) | ~10 | Own | ◐ |
| Plots & charts (XY, 3D, contour, axes, traces, markers, legend) | ~25 | Own | ◐ |
| 3D plot interaction (pan, spin, zoom, reset view) + cursors | 4 icons + 3 cursors | Own; system cursors where possible | ☐ |
| Regions & layout (align, group, area/collapse, page break, spacing) | ~20 | Own + custom | ☐ |
| Page setup (header/footer, page number, size, orientation, margins, draft/page view) | ~30 | Own | ◐ |
| Text formatting (font, size, colour, bold/italic, sub/superscript, paragraph styles) | ~20 | Own | ☐ |
| Status & messages (error, warning, info, help, redefinition warning) | ~10 | Own, semantic theme colours | ☐ |
| Help & learning (help, tutorials, examples) | ~18 | Own (only what we actually ship) | ◐ |

Not needed (Mathcad-specific features we don't replicate): licence wizard art, PTC
server / check-in / check-out, Creo integration, Excel/OLE components, "freemium"
markers, docking-library hint images.

### Fonts

| Use | Mathcad ref. | Mathcrab plan | Status |
|---|---|---|---|
| Math | `MathcadUniMath*` (4 proprietary OTFs) | STIX Two Math (OFL), per RFC 0003 | ☐ |
| UI | Segoe UI (system) | Inter Regular (OFL), static instance subset to Latin/Greek/maths, UI chrome only | ☑ |
| PDF text | — | Liberation Sans (bundled) until the UI/math fonts land | ☑ |

### Theme

| Item | Mathcrab plan | Status |
|---|---|---|
| Colour tokens | Named semantic palette (surface, text, accent, error/warning/ok, selection, region outline) for light + dark, applied through `egui::Visuals` instead of scattered `Color32` literals | ◐ (`Palette` gained chrome/accent, page-shadow and grid tokens; literals still live in `app.rs`) |
| Accent colour | Brand orange `#F26B1D`; UI uses a darker `#B04408` (light) / lighter `#FF8C46` (dark) for text, and coral `#D85A2A` / `#FF8A57` for icon accents | ☑ |
| Shape & spacing | Rounded corners, consistent spacing scale, subtle shadows | ◐ (6 px widget, 8 px menu, 12 px window corners) |
| Worksheet page | Paper colour/shadow in light and dark; dark-mode worksheet that still prints light | ◐ (light paper with soft shadow in both themes; layout grid tokens `grid_minor`/`grid_major`, never printed) |

## Proposed layout

```
crates/mathcrab-app/assets/
  branding/   icon/ (mathcrab.svg + generated PNG/ICO/ICNS), splash/ (splash.blend, splash.png)
  icons/      <name>.svg (earlier drawings; the live set is src/icons.rs)
  fonts/      *.ttf / *.otf + LICENSE.txt
  LICENSES.md provenance table for third-party assets
```

Raster/platform outputs (ICO, ICNS, PNG sets) are generated from the SVG masters by a
script rather than hand-exported.

## Provenance

| Asset | Source | Licence |
|---|---|---|
| Liberation Sans | liberationfonts | OFL-1.1 |
| Splash crab, ∑, backdrop (`branding/splash/splash.blend`) | Modelled for Mathcrab (Ferris-inspired, not the official artwork) | Project licence (MIT OR Apache-2.0) |
| UI icons (`src/icons.rs`, `assets/icons/*.svg`) | Drawn for Mathcrab | Project licence (MIT OR Apache-2.0) |
| Splash wordmark font: Inter Bold (packed in `splash.blend`) | rsms/inter | OFL-1.1 |
| App icon (`branding/icon/mathcrab.svg`, drawn by `draw_icon.py`) | Drawn for Mathcrab | Project licence (MIT OR Apache-2.0) |
| UI font: Inter Regular (`fonts/Inter-Regular.ttf`, static subset of Inter 4.1) | rsms/inter, licence in `fonts/Inter-OFL.txt` | OFL-1.1 |

## Reference material

The Mathcad originals are embedded .NET resources in the install's satellite assemblies
(`en-US/MathcadPrime.resources.dll` holds ~580 of them; extraction notes live in the
reference source tree). See [`AGENTS.md`](../AGENTS.md) for how to locate and consult the
reference source.
