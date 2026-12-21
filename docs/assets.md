# Visual identity & asset plan

Mathcrab gets its **own** look. It should be recognisably a worksheet calculator, but not
a 1:1 copy of Mathcad Prime, and somewhat more modern: flat, consistent, light/dark-aware.
This document lists every kind of visual asset the app needs, what Mathcad ships for the
same purpose (as a *checklist*, not a template), and the status of our replacement.

Related: [RFC 0003](rfcs/0003-gui-toolkit.md) (toolkit, fonts, theming requirements),
[`roadmap.md`](roadmap.md).

## Ground rules

1. **No proprietary assets.** Never commit, bundle, trace, recolour or "redraw from" PTC
   images, icons, fonts, splash screens or screenshots. The Mathcad inventory below exists
   only so we know *which* assets are needed. Design from the function ("insert matrix"),
   not from their picture.
2. **Open licences only.** Bundled third-party fonts/icons must be OFL-1.1, Apache-2.0,
   MIT, ISC or CC0/CC-BY, with the licence text shipped next to the files (see
   `crates/mathcrab-app/assets/fonts/LICENSE.txt`). Record the source and licence of every
   third-party asset in the table under [Provenance](#provenance).
3. **Source files are committed.** Icons and logos are authored as SVG (or code-drawn in
   egui); rendered art (the splash) keeps its `.blend` scene next to the render. Raster
   files (PNG/ICO/ICNS) are build outputs of those sources.
4. **Only the logo is baked into images.** The "Mathcrab" wordmark may be part of the
   art, but version, copyright and status messages are drawn at runtime, so they stay
   translatable and never go stale. One language-neutral image instead of one per locale.
5. **Light and dark.** Every asset must read well on both themes (RFC 0003 requires
   following the system theme). Prefer single-colour icons tinted from the active theme.
6. **Respect reduce-motion.** Any animation (e.g. the splash) must have a static
   fallback when `reduce_motion` is set in preferences.

## Current state (app)

- Toolbar, menu and dialog buttons carry the own icon set next to their labels
  (`src/icons.rs` rasterises the SVGs with the theme's text colour via `resvg`).
- Window icon and Wayland/X11 app id are set in `main.rs`; Linux `.desktop` + MIME
  files live in `packaging/linux/` (see `packaging/README.md`).
- The desktop binary shows the splash over the first frames (click/key dismisses it);
  Help → About shows the same art with runtime version and licence text.
- Theme: warm neutral chrome, brand-orange accent for selection, focus, caret and
  links, 6 px widget corners (`apply_display_preferences` / `Palette` in `app.rs`).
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
| Splash / loading screen | 720×450 PNG per locale (10×), version + copyright baked in; static, fades after 0.3 s | See [Splash concept](#splash-concept). Art done (`branding/splash/splash.png`); shown at startup over the first frames (`branding.rs`, `show_splash`) | ☑ |
| About dialog art | `mathcad_about_*`, PTC logo | Splash art + runtime version/licence text (Help → About Mathcrab…) | ☑ |
| App-menu button | 3-state round "Prime" button | Not needed (egui menu bar) unless the shell design calls for it | — |

### Platform icons

| Asset | Mathcad ref. | Mathcrab plan | Status |
|---|---|---|---|
| App icon | `mathcadprime.ico` | SVG master → ICO (Windows), ICNS (macOS), PNG set 16–512 (Linux `hicolor`); set via `ViewportBuilder::with_icon`. Done: `branding/icon/mathcrab.svg` → `build_icons.py` | ☑ |
| Worksheet file icon | `MCDXFile.ico`, `MCTXFile.ico` (template) | `.mcrab` document icon (template icon only if templates are added) | ☐ |
| Linux desktop entry | — | `.desktop` file + MIME type `application/x-mathcrab-worksheet` (`packaging/linux/`) | ☑ |

### UI icons

All icons are **drawn for Mathcrab** (no third-party set) in
`crates/mathcrab-app/assets/icons/<name>.svg`. Style rules, so new icons match:

- 24×24 viewBox, content inside 2–22; 1.75 stroke, round caps and joins, no fills
  except accents.
- Base strokes use `currentColor` (the app substitutes the theme's text colour).
- **One accent element per icon** in brand orange `#F26B1D`, via classes:
  `.a` accent stroke, `.f` accent fill (small dots), `.t` 18 % orange tint for areas.
  The accent marks the action or object (the plus on "new", the arrow on "save").
- Drawn from geometry only, no `<text>`, so rendering never depends on fonts.
- Must read at 16 px and look right on light and dark backgrounds.

First batch (32): file-new, file-open, save, save-as, export-pdf, print, undo, redo,
duplicate, delete, zoom-in/out, page-setup/add/remove/prev/next, math-region,
text-region, define, evaluate, calculate, matrix, integral, sum, units, plot-xy, help,
keyboard, preferences, history, theme. Status below is ◐ where that batch covers part of
the group.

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
| Accent colour | Brand orange `#F26B1D`; UI uses a darker `#B04408` (light) / lighter `#FF8C46` (dark) for text-level contrast | ☑ |
| Shape & spacing | Rounded corners, consistent spacing scale, subtle shadows | ◐ (6 px widget, 8 px menu, 12 px window corners; splash shadow) |
| Worksheet page | Paper colour/shadow in light and dark; dark-mode worksheet that still prints light | ◐ (light paper with soft shadow in both themes; layout grid tokens `grid_minor`/`grid_major`, never printed) |

## Splash concept

The name comes from Rust (Ferris the crab), so the splash leans into that.

- **Look:** 3D render made in Blender: a stylised, toy-like Ferris-style crab (glossy shell,
  crown spikes, eye stalks, raised claws) next to a chrome ∑ on a clean, modern orange background, with the written
  "Mathcrab" logo. Orange is the brand accent and clearly different from Mathcad's
  green/black.
- **Pipeline:** `assets/branding/splash/splash.blend` (source) → Cycles render →
  `splash.png` at 2× (1440×900) for HiDPI, shown at 720×450 logical.
- **Runtime overlay:** version, copyright line and a thin progress/status line are drawn
  by egui on top of a reserved calm area of the image (e.g. bottom strip).
- **Models:** our own, CC0 (Poly Haven), or CC-BY with credit in the provenance table.
  No models of unclear licence; no use of the official Ferris artwork beyond its CC0
  terms.
- **Dark mode:** the splash is the same in both themes; it's a self-contained image.
- **Reduce motion:** static image, no fade (startup splash disappears without the 0.3 s fade).

## Proposed layout

```
crates/mathcrab-app/assets/
  branding/   icon/ (mathcrab.svg + generated PNG/ICO/ICNS), splash/ (splash.blend, splash.png)
  icons/      <name>.svg (one per concept, kebab-case)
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
| UI icons (`assets/icons/*.svg`) | Drawn for Mathcrab | Project licence (MIT OR Apache-2.0) |
| Splash wordmark font: Inter Bold (packed in `splash.blend`) | rsms/inter | OFL-1.1 |
| App icon (`branding/icon/mathcrab.svg`, drawn by `draw_icon.py`) | Drawn for Mathcrab | Project licence (MIT OR Apache-2.0) |
| UI font: Inter Regular (`fonts/Inter-Regular.ttf`, static subset of Inter 4.1) | rsms/inter, licence in `fonts/Inter-OFL.txt` | OFL-1.1 |

## Reference material (maintainers only)

The Mathcad originals are embedded .NET resources in the install's satellite assemblies
(`en-US/MathcadPrime.resources.dll` holds ~580 of them; the decompiled C# does not
contain them). Extraction notes live in the private `Mathcrab-decompile` repo. Use them
only to check coverage against this list.
