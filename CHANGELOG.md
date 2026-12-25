# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Open and edit Mathcad `.mcdx` files directly: Save writes back to the same `.mcdx` archive and preserves untouched media, Excel and document-property entries, with a one-time confirmation when conversion warnings or Mathcrab-only content would be lost and an optional "Save as .mcrab..." (#278).
- Destructuring vector and matrix definitions: `[a; b] := [1; 2]` and
  `[a, b] := [1, 2]` define all targets at once, and `[x[i+1]; y[i+1]] := ...`
  repeats over range variables. Indexed targets can update existing arrays.
  Global definitions (`≡`) and program local assignments (`[a; b] ← [1; 2]`)
  work the same way. `.mcdx` files with matrix definition targets import, and
  `.mcrab`, HTML and RTF keep them.
- 3D and contour plots over range variables: with `u := 0, 0.1..6` and
  `v := -3..3`, a surface `f(u, v)` has a node for each pair, and a vector of
  three elements over one range is a curve.
- `factor` with numbers it may use: `factor, sqrt(2)`, `factor, i`, or
  `factor, real` and `factor, complex` for decimal factors. It also factors
  rational functions and polynomials in several variables.
- `series` with several variables (`series, x, y, 3`) and with half powers, as in
  `sqrt(sin(x))`.
- Spell check of headers and footers, with the same waves, suggestions and F7.
- `Odesolve` takes a method as its last argument: `"adams/bdf"`, `"fixed"`,
  `"adaptive"` or `"radau"`. The one chosen in a Mathcad worksheet is read. A
  message says when another function was set to an algorithm that Mathcrab does
  not have.
- Image processing, under "Image processing" in the functions (#220):
  - edges: `sobel`, `prewitt`, `roberts`, `freichen`, `kirsch`, `robinson3`,
    `robinson5`, `compgrad`, `rowgrad`, `colgrad` and `canny`
  - filters: `centsmooth`, `getnoise`, `quantfilt`, `wiener2d`, and `funconv`,
    `funcdeconv`, `matconv` and `matdeconv` for frequencies
  - morphology: `erode`, `dilate`, `open`, `close`, the same for grayscale,
    `thin` and `skeleton`
  - objects: `concomp`, `cnvxhull`, `distform`, `moment_invariant`,
    `shape_features` and `reg_grow`
  - brightness: histograms, `equalize`, `binarize`, `threshold`, `clip`, `scale`,
    `invertimage`, `funmap`, `levelmap` and `addnoise`
  - geometry and combinations: `rotate`, `zoom`, `translate`, `horzflip`,
    `vertflip`, `center`, `putregion`, `blend`, `mask`, `and` and `or`
  - colors: conversions between RGB, HLS, HSV, YIQ, YCbCr and gray, and
    `extract`, `replace` and `subcolor` for packed images
- Files for images: `READBMP`, `READRGB`, `READ_RED`, `READ_HLS`, `READ_HSV` and
  their relatives, `WRITEBMP`, `WRITERGB`, `WRITE_HLS` and `WRITE_HSV`.
  `READ_IMAGE` also reads JPEG, GIF, TIFF, TGA and PPM files (#220).
- Design of experiments, under "Design of experiments" in the functions (#219):
  - designs: `fullfact`, `fractfact` (with `fractruns`, `fractresol` and
    `fractalias`), `plackettburman`, `boxbehnken`, `boxwilson`, `taguchi`,
    `mtaguchi`, and `block`, `foldover`, `randomize` and `doelabel` to change them
  - results: `quickscreen`, `effects`, `anova` and `effectsgraph`
  - regression with several factors: `polyfit`, `polyfitc`, `polyfitstat` and
    `multidfit`
  - simulation: `montecarlo` with `Normal`, `LogNormal`, `Uniform` and `Weibull`
- `boxplot`, `boxplotgraph` and `pareto` (#219).
- Built-in functions can be arguments and elements of arrays: `f(sin, 1)` or
  `[Normal; Uniform]` (#219).
- Spell check of text blocks in English (US and UK) and German, without a network
  connection. Unknown words get a red wave, and the right-click menu has
  suggestions, "Ignore in this worksheet" and "Add to dictionary". F7 goes to the
  next mistake. "Spelling" on the Text tab switches the check on or off, sets the
  language of the worksheet and lists your own words. Waves are never printed or
  exported (#210).
- "Excel data…" shows the cells of an Excel file. Select them with the mouse,
  choose the sheet, and it inserts the finished `READEXCEL` (#211).
- "Keep a copy" in the right-click menu of an included worksheet stores its
  definitions in the worksheet, so that it also calculates without the file. The
  block says when the file has changed, and its refresh button updates the
  copy (#211).
- `READEXCEL` accepts sheet numbers (`"[1]A1:B3"`), a value for empty cells, and
  what to do with blank rows (#211).
- Templates: "New from template…" and "Save as template…" in the File menu. A new
  worksheet gets everything in the template (page setup, headers, styles,
  settings and blocks) and never changes its file. One template can be used for
  every new worksheet. Mathcad templates (`.mctx`) work as well (#209).
- Tags: "Add tag…" in the right-click menu of a block, or "Tag" on the Text tab,
  gives it a name that links in text can lead to. Two blocks cannot have the same
  tag, and links follow a renamed one. Tags are saved, read from Mathcad
  worksheets, and kept as link targets in PDF, HTML and RTF files (#208).
- Links are followed with Ctrl+click or "Open link": to web pages, to a tagged
  block (areas around it are expanded), and to other files or a tagged block in
  another worksheet. The link dialog lists the tagged blocks. A message says when
  a target is missing, and links do not start programs (#208).
- Definitions of array elements over range variables: `v[k] := k^2`,
  `M[i, j] := i + j`, single elements such as `M[4, 5] := 1`, and whole columns.
  Elements left out are 0, and later elements may use the earlier ones, as in
  `x[k + 1] := x[k]/2`. They are read from Mathcad worksheets as well (#259).
- An evaluation with range variables, such as `k^2 =`, shows all its values, and
  a vector in one row takes one index (#259).
- XY and polar plots over range variables draw a point for each value, with a
  line for each value of a second range variable (#259).
- Fourier, wavelet and signal processing functions: transforms (`dft`, `dftr`,
  `dht`, `dct`, `sintr`, `chirpz`, `stft` and their inverses), wavelets (`wave`,
  `wave2d`, `wavescale`, `cpt`), cepstra, time-frequency distributions
  (`timecorr`, `timefreq`), windows, noise, correlations and models (`covar`,
  `lcorr`, `plcorr`, `burg`, `yulew`, `music`), `phase`, `phasecor`, `quantize`
  and `walsh`. A new group "Digital Filters" has the design of filters
  (`lowpass`, `remez`, `butter`, `cheby1`, `cheby2`, `bessel`, `iirlow` and
  others), their use (`response`, `gain`, `grpdelay`, `fftfilt`, `filtfilt`) and
  changes of the sampling rate (`multirate`, `resample`, `upsample`) (#218).
- Function analysis in symbolic evaluation: `discontPoints` and `isContinuous`,
  and `localMinima`, `localMaxima`, `localExtrema`, `globalMinima`,
  `globalMaxima` and `globalExtrema`, on the whole range or on an interval. With
  `fully` the points of a periodic function are families with `_n` (#216).
- `solve` handles `3·sin(x) + 4·cos(x) = 2` and equations in which every term has
  the same exponential, and `(√13)^3` is shortened to `13·√13`.
- Curve fitting with confidence limits: `LeastSquaresFit`, `confidence`,
  `rationalfit` and `rationalfitnp`, and splines that find their own knots:
  `Spline2`, `Binterp` and `DWS` (#216).
- Data analysis functions: outliers (`Grubbs`, `GrubbsClassic`, `ThreeSigma`,
  `trim`), missing values (`markNaN`, `matchNaN`, `filterNaN`), `order`, `Rank`,
  local extrema (`localmax`, `localmin`), principal components (`Nipals`,
  `Nipals2`, `scores`, `loadings`, `PCAvariance`, `PCAeigenvals`), probability
  plots (`qqplot`), and the tests `Ftest`, `kendltau`, `kendltau2`, `Spear` and
  `contingtbl` (#216).
- Interpolation with `polycoeff`, `polyint`, `polyiter`, `rationalint`,
  `Thiele`, `Thielecoeff` and `Bicubic2D`, prediction with `predict`, and
  smoothing with `expsmooth` and `VSmooth` (#216).
- The Bessel, Airy, Hankel and Kelvin functions of complex numbers, any order,
  and in their scaled versions (`J0.sc`, `Ai.sc` and so on), and the special
  functions Mathcrab lacked: `Ei`, `li`, `Li`, `Si`, `Ci`, `Shi`, `Chi`,
  `FresnelC`, `FresnelS`, `Zeta`, `Psi`, `dilog`, `polylog`, `LambertW`, the
  elliptic integrals, `beta`, `fact2`, `fhyper`, `mhyper`, `hypergeom`,
  `IsPrime`, `numer` and `denom` (#214).
- Symbolic evaluation works with these functions: exact values
  (`Γ(1/2)` is `√π`), derivatives, series, limits, `float`, integrals such as
  `sin(x)/x`, `exp(-x^2)` and `1/ln(x)`, and equations such as `x·e^x = 5`, which
  `solve` answers with `LambertW` (#214).
- Names defined with `:=` stand for their values in symbolic evaluation, as in
  Mathcad: after `x := 4`, `x^2 + 2 →` is 18. `explicit` keeps the names, or puts
  the values of the listed ones in place without calculating:
  `a·b → explicit, a, b` is `30.7·5.9`. A decimal number gives a decimal result,
  and `factor` splits a number into its primes.
- Arrays can hold other arrays: `n := [[1; 2]; 3]`, or `q[i] ← identity(i)` in a
  program. New worksheets show the inner arrays in full; Results > Expand nested
  arrays switches between that and their size, such as `[2×1]`.
- `NaN` (or `undefined`) stands for a missing value. Calculations with it give
  `NaN`, `IsNaN` finds it, and plots leave a gap.
- `clear.sym` removes the symbolic value of a variable and keeps the number
  (#214).
- Symbolic keywords `cauchy` (principal value of an integral), `decomp` (names
  the repeated parts of a long result) and `using` (names for the generated
  variables of `solve, fully`); `combine` and `rewrite` know every function
  family; `solve` takes `generated`, `coeffs` takes `degree`, `fourier` and
  `invfourier` take `nfact` and `ofact`, and `assume` takes `even`, `odd`,
  `integer`, `RealRange` and bounds on both sides (`0 < x < 5`). The Symbolics
  menu lists each modifier under the keyword it belongs to and writes it behind
  that keyword (#215).
- `=` behind a definition shows its value: `F := m·a = 20 N`, with a unit of your
  choice. Mathcad files keep it too.
- A result shows an empty box for its unit while it is edited, and a click on the
  result leads there. It takes units such as `kN·m` and `km/hr` as well. An
  operator typed into the empty box continues the expression.
- Functions Mathcad has and Mathcrab lacked: `genvals`, `genvecs`, `kronecker`,
  `norm`, `convolve`, `crosscorr`, `deconvolve`, `fvc`, `fvadj`, `cnper`,
  `crate`, `logspace`, `logpts`, `vec`, `ε`, the conversions between
  rectangular, polar, cylindrical and spherical coordinates, `ln0`, `time`,
  `format`, `SIUnitsOf`, `getVariables`, `hasVariables` and `clear` (#213).
- `READFILE` and `WRITEFILE` for delimited, fixed-width and Excel files,
  `READBIN` and `WRITEBIN` for binary files, and `READWAV`, `WRITEWAV` and
  `GETWAVINFO` for sound files (#213).
- `DMS`, `FIF` and `hhmmss` read angles, lengths and times in mixed units, and
  as the unit of a result they write one: `L = 5' 3-1/2"` (#213).
- Functions of numbers such as `sin`, `ln` and `mod` work on each element of a
  vector, and functions that need a vector accept a matrix of one column (#213).
- Text styles belong to the worksheet. The Styles menu shows every style in its
  own look; the pencil changes one, together with all text that uses it, and
  "New style…" makes one from the text at the cursor. Words formatted by hand
  keep their look. Styles are read from Mathcad files, and there is a Subtitle
  (#202).
- The Page tab has a page color for the paper on screen, in PDF and in HTML, and
  a switch for the darker lines of the grid. Both are saved in the worksheet and
  read from Mathcad files (#207).
- "Add line", "Remove line" and "Close gap" on the Page tab move everything below
  the cursor. On the empty page Enter adds a line, and Del and Backspace remove
  the empty line below or above, never so far that blocks overlap (#207).
- Ctrl+P prints the worksheet (#207).
- Calculation options on the Calculate tab: approximate equality, text positions
  from ORIGIN, strict singularity and unit values in symbolic results. "Base
  units only" on the Results tab writes `5 kg·m/s²` instead of `5 N` (#206).
- A name that is defined although it already has a meaning, such as `m := 5`,
  gets a wavy line, and pointing at it says what it replaces. "Redefinition
  warnings" on the Calculate tab picks which names count (#206).
- "Calculate all" (Ctrl+F5) calculates every block again, also those that are up
  to date, for example after a data file has changed (#206).
- Every block can be dragged with the mouse and moved with the arrow keys, also
  solve blocks with everything inside and areas, which move up and down. New
  solve blocks, areas and included worksheets land at the insertion mark. A
  block put into an open area belongs to it. Near the end of a page a new block
  moves up instead of onto the next page (#190).
- All of Mathcad's differential equation solvers: `Adams` (variable order),
  `AdamsBDF`, `BDF`, `Radau`, `Rkadapt`, `rkfixed`, `Bulstoer`, `Stiffb`,
  `Stiffr`, `statespace`, `sbval`, `bvalfit`, `numol`, `relax`, `multigrid` and
  the rest of the family. `Odesolve` and `Pdesolve` are written as equations in
  a solve block, with derivatives, conditions and units as in a textbook
  (#217).
- Everything a solve block finds can be used below it: the unknowns, the name
  in `a := Find(x)`, and the functions found by `Odesolve` and `Pdesolve`, also
  in plots (#217).
- Long calculations go on in the background. The worksheet stays usable,
  results appear one after the other, and the status bar shows `Calculating…`
  with a button that stops the calculation. What was stopped waits until it is
  changed or needed, or until Calculate is pressed (#217).
- Plots have all of Mathcad's trace types: line, column, bar, stem, step,
  waterfall, error bars, box and effects. The line and the symbol of a trace
  are chosen separately, columns, bars and boxes of several traces stand side
  by side, and a vector of texts names the places on an axis. New are the
  dash-dot-dot line, star and hollow symbols, the number of points of a trace,
  hidden tick marks and tick values, the number notation of an axis, and a
  Titles window that also opens with a double click on the plot. All of it is
  read from `.mcdx` files (#205).
- Drop-downs, list boxes and radio buttons choose a row of a table with one or
  more value columns, each with a title and a unit. One column gives its value,
  several give a vector such as area and inertia of the chosen beam, and an
  empty value gives the text of the row. Cells copied from a spreadsheet can be
  pasted into the table, with headings such as `A [cm^2]`. New are the list box
  and a button that calculates again when it is clicked, also when automatic
  calculation is off (#204).
- Input controls read `name := [control]` and are set up on the worksheet. A new
  slider, check box, drop-down, input field or radio group starts without a
  name or sample data and opens its settings: name, label, unit, range and step,
  values of a check box, and choices that can be added, removed and reordered.
  Math follows while a slider is dragged; the field beside it takes exact values,
  also with a unit such as `25 kN`. Settings that make no sense are refused with
  the reason. `Hide left side` in the right-click menu leaves only the control,
  and the PDF shows controls as on the screen (#203).
- The Math tab sets the font, size, bold, italic, underline, color and
  background of the selected math blocks, or of all math when none is selected.
  A block keeps only what differs from the worksheet. Fractions, roots and
  indices scale with the size, PDF matches the screen, and `.mcdx` import keeps
  the formatting (#201).
- A label on a name is part of the name. With `m := 5·kg`, an `m` labelled as a
  unit is still the metre, and a constant `x` and a variable `x` can have
  different values. Labels survive editing, saving, copying and reopening, and
  `.mcdx` import keeps those that make a difference. The Label menu shows the
  label of the name at the cursor (#201).
- Text blocks can have a background color, on screen and in PDF, HTML and RTF
  exports. Text, math and links without a color of their own stay readable on
  dark backgrounds.
- With nothing selected, the Text tab sets how text blocks added to the
  worksheet from now on look (font, size, colors, bold, background). The
  setting is saved with the worksheet; `.mcdx` import keeps it and the
  backgrounds of text blocks. The tab says what its controls change.
- Selected text blocks can be formatted as a whole, and plain text from old or
  imported worksheets can be formatted at all.
- The expressions and limits around a plot are real math: `sin(x)/x` is a
  fraction while it is typed, and all shortcuts, templates and symbols of the
  Math tab work there. The row of a tall expression grows and the plot makes
  room for it; many expressions go side by side. The curve follows as soon as
  the expression is complete and stays as it was until then (#199).
- In a plot, `,` starts the next expression, the arrow keys walk from one to the
  next, `Tab` goes through empty boxes and then to the next field, and
  `Backspace` in an empty expression removes it (#199).
- The caret can go behind the result of `→` with `Right`, `End` or a click.
  `Backspace` there removes the arrow with its result, and so does `Delete` in
  front of it; `=` works the same way. If keywords were typed, the first press
  marks them red and the second removes them (#194).
- Blocks are shown as selected while the selection rectangle is dragged over
  them, not only after letting go. `Esc` gives the rectangle up and brings the
  earlier selection back; `Ctrl` or `Shift` adds to it.
- The shortcuts window (`F1`) is grouped, in two columns, and has a search field
  that finds names, keys and groups. It is made from the same table that runs
  the keys, and the hints and menus take their keys from it too (#187).
- The status bar says in plain words whether everything is calculated, how many
  errors there are and how many blocks the worksheet has, with those inside
  areas and solve blocks. Clicking "Not calculated" calculates, clicking the
  errors goes to the next one, and clicking the page number opens a field to go
  to any page (#187).
- Headers and footers are edited with a Ribbon tab of their own, with the same
  text tools as the Text tab (#187).
- `Ctrl+Enter` and New page on the Insert and Page tabs and in the right-click
  menu add a page right after the current one, also between two pages, and
  continue on its first square. Nothing moves on the current page (#196).
- `Enter` and `Down` on the last row of a page continue on the next page in the
  same column, adding a page after the last one. `Up` on the first row goes back
  to the page above (#196).
- Page setup shows the page with its squares while you choose. It has all paper
  sizes of Mathcad (A1 to A5, Letter, Legal, Ledger), Narrow, Normal and Wide
  margins, and exact margins in mm or inches. It opens with the pages of the
  current worksheet and changes them as one undo step; a check box also keeps
  the setup for new worksheets.
- The page grid only has whole squares: 5 mm on metric paper, 0.2 in on US
  paper, starting at the corner of the content area. New A4 pages get 32 × 49
  squares with 25 mm side and 26 mm top and bottom margins, new Letter pages
  32 × 45 squares with 1.05 in side margins; other margins are adjusted by less
  than half a square. Blocks, the insertion mark and dragging use the same
  squares, and opening an existing file moves nothing (#195).
- Right-click menus for blocks, areas, the content being edited and the empty
  page, also opened with the Menu key or Shift+F10. The page menu inserts at the
  spot that was clicked. Symbolic results can hide their left side or their
  keywords there; both are shown again while editing (#188).
- An Edit menu beside File: cut, copy, paste, select all, duplicate, delete,
  find and replace, each with its shortcut (#186).
- Tabs that only appear when they apply: Plot while a plot is selected, Matrix
  while the cursor is in a matrix, Area while an area is selected (#184, #186).
- The matrix size picker is used by pointing, with the arrow keys or by typing
  up to 50 rows and columns. The squares, a picture of the matrix, the two
  fields and the button always show the same size. It starts over each time and
  inserts on the first click (#184).
- Zero, complex and scientific thresholds take exact typed values (#186).
- The Functions panel has one searchable, alphabetical list with a line of
  explanation per function. A click inserts the function (#185).
- Previous and next page, with the page number, are in the status bar (#186).
- Operators and Calculus are picture menus: large icons typeset by Mathcrab
  itself, with the name and the keyboard shortcut below, five per row and in
  alphabetical order. An icon is drawn from the same edit the tile performs, so
  it always shows what will be inserted. Operators has a search field; Enter
  inserts the first match (#182).
- Addition, subtraction, multiplication, logic operators, `<` and `>` are in the
  Operators menu. `Ctrl+D` inserts a partial derivative, `Ctrl+L` a limit and
  `Ctrl+Shift+9` a complex conjugate while editing math. With a region selected,
  `Ctrl+D` still duplicates it (#182).
- `TOL`, `CTOL`, `ORIGIN` and the random seed take exact typed values such as
  `1e-5`, with a stepper and a reset button. Invalid text is refused with a
  reason and the old value stays (#182).
- `Ctrl+.` and the Symbolics keywords work on definitions: `f(x) := x^2 →`,
  `a := (x+1)^2 → expand` and `x ≡ 2 + 3 →` show the symbolic result and define
  the name as that result for the regions below. The caret may be anywhere in
  the statement; the arrow always goes to its right end.
- Symbolic and numeric evaluation can be chained, `1/2 + 1/4 → =`, with an
  optional display unit. `Ctrl+.` on `expr =` keeps the `=`, and `=` behind an
  arrow adds it. Chains are imported from `.mcdx`, saved in `.mcrab` and exported
  to PDF, HTML and RTF.
- `Ctrl+'` inserts the prime operator: `f′(x)` is the derivative of a defined
  function of one argument, `f″(x)` the second, numerically and symbolically. A
  typed apostrophe is still an ordinary character of a name: `f'` means only
  what the worksheet defines it as.
- Names may contain prime marks (`'` and `′`) after their first character, as in
  Mathcad Prime, so `f'`, `y''` and `f'(x) := x^2` can be typed, evaluated and
  saved. Names such as `f'` imported from `.mcdx` keep their spelling instead of
  becoming `f_prime` (#169).
- Headers and footers are edited in place on the page, as in Mathcad Prime
  (#173). Double-click the top or bottom margin of any page, or use the Header
  and Footer commands on the Document tab. The body is dimmed, the margin is
  highlighted, and a toolbar above the page has fields, text, math, images,
  formatting, first-page slots and page numbering. `Esc`, Close or a
  double-click on the body leaves.
- Header and footer items can be placed anywhere in the margin: click and type,
  drag with snapping to the grid (`Alt` turns it off), nudge with the arrow keys,
  and resize images by their corner. Page numbers, file names and dates go
  inside the text at the caret or stand alone, and show their live values.
  Every change is an undo step of the worksheet (#173).
- Positions and sizes of header/footer items are saved in `.mcrab`, imported from
  `.mcdx`, and kept in PDF, HTML and RTF exports. Items without a position keep
  their automatic layout, and older files open unchanged (#173).
- Left-, center- and right-aligned header/footer items share one line when they
  fit, on the canvas and in PDF, HTML and RTF exports (#173).
- Hovered, selected and edited regions have a move band that reaches 10 screen
  pixels outside their box at every zoom, with a visible grip, so even a region
  holding just `x` is easy to grab. The band also moves a region that is being
  edited. The pointer shape shows whether a press grabs, resizes, places the
  caret or places the crosshair.
- Dragging a region that is part of a multi-selection moves the whole selection,
  and arrow keys, Delete and Backspace act on every selected region, each as one
  undo step. Shift+click extends the selection like Ctrl+click.
- `Esc` cancels a region move or resize and puts every region back.
- Arrow keys move the crosshair on the blank canvas one grid cell and enter the
  region they reach.
- Pasting text on the blank canvas creates a text region at the crosshair.
- Dragging inside a math region being edited selects the expression under the
  drag.
- `Home`/`End` move to the start or end of an expression or program line,
  `Ctrl+Left`/`Ctrl+Right` move by whole tokens and structures, and
  `Shift+Left`/`Right`/`Up`/`Home`/`End` extend the selection in the math editor.
  `Shift+Down`, `Ctrl+Down` and `Ctrl+Space` shrink it and `Ctrl+Shift+Space`
  selects everything, as in Mathcad Prime.
- `Space` after the first word of a new math region turns the region into text,
  so notes can be typed directly on the page. Undo brings the math region back.
- The rest of Mathcad's unit catalogue, 57 units: customary force, pressure, load,
  torque, flow and power units (`kip`, `ksf`, `plf`, `in·lbf`, `gpm`, `bhp`, …),
  the BTU and calorie variants, `G`, `Oe`, `Angstrom`, `furlong`, `fortnight` and
  more. They are in the Units menu, which has new groups for area, line load, unit
  weight, torque, flow, viscosity and magnetic units (#212).
- `DMS`, `FIF` and `hhmmss` scale a number by degrees, feet and hours; `¤` counts
  currency and has no dimension (#212).
- Physical constants `c`, `ℏ`, `e_c`, `μ_0`, `ε_0`, `m_u`, `N_A`, `σ`, `R_∞` and
  `Φ_0`, also in Mathcad's dotted spelling (`N.A`, `μ.0`, `R.∞`) (#212).
- Equation editor keyboard parity with Mathcad Prime 12: `Shift+Enter` adds a
  symbolic keyword row below the current one in `→` evaluations (`Up`/`Down`
  move between stacked rows and Backspace/Delete removes an empty row),
  `Shift+Backspace` deletes the current matrix column, and `Ctrl+J` converts
  typed program keywords (`if`, `for`, `while`, `return`, `else`, …) into
  program operators (#274).
- Every unit and constant name of Mathcad Prime, also written out (`watt`, `mole`,
  `liter`, `sec`), and the constants `h`, `k`, `R_gas` and `α`. The Units menu has
  more everyday units: `L`, `gal`, `acre`, `mph`, `rpm`, `atm`, `mol` and others
  (#212).

### Removed
- The page break block. A new page does the same job. Older worksheets and
  Mathcad files that contain one open without it, with the content in the same
  place (#196).

### Changed
- **Breaking:** the number of `series` counts terms from the first power that
  occurs, as in Mathcad. `exp(x) -> series, x, 4` ends with `x^3`.
- **Breaking:** `confrac` gives a vector of partial quotients, and for functions a
  matrix with two columns. `confrac, fraction` writes the nested fraction, and a
  number sets the digits or the order.
- Plots read up to 262,144 values for each trace instead of 4,096.
- New worksheets are called "Untitled", "Untitled 2" and so on.
- Opening a worksheet that is open already shows its tab instead of a second
  copy (#221).
- Units and built-in constants in math are orange, the color of Mathcrab, instead
  of dark blue and green, on screen and in PDF.
- **`g` is now standard gravity, 9.80665 m/s², as in Mathcad, and the gram is
  `gm`.** Worksheets that use `g` for grams give different results until it is
  changed to `gm`. `kg`, `mg` and the other prefixed grams stay the same (#212).
- `Backspace` or `Delete` in an already empty math or text block removes the
  block and puts the crosshair in its place, so typing starts a new one there.
  Header and footer items and a solve block without equations work the same way.
  The key press that deletes the last character never removes the block, even
  when the key is held down, and one undo brings the block back (#193).
- Leaving an empty math or text block removes it, also when it is a text block or
  had content before; so far only new math regions were removed (#193).
- Blocks can no longer be in the page margins, only headers and footers. Moving,
  resizing, pasting and inserting stop at the margin. Math that gets too wide
  while typing moves to the left and then gets a smaller font, text wraps, and
  images, tables and plots become smaller. A block that grows over the end of a
  page goes on the next one.
- A worksheet or template whose blocks reach into the margins opens with margins
  that hold them. The left and right margins are always equal then, and the
  content moves along by less than a grid square to stay on the lines. Top and
  bottom are fitted separately.
- `²`, `³` and the other superscript digits type a power in math, like `^2`. When
  the digit is deleted, the empty exponent stays for another value.
- Empty cells are `NaN` in `READEXCEL`, as in Mathcad, instead of 0 (#211).
- `pspectrum` and `cspectrum` use the same scale, tapered window and sign of the
  phase as Mathcad.
- The keywords `fourier` and `invfourier` use the same sign and the same
  variable `ω` as Mathcad: `exp(-2t)·Φ(t)` becomes `1/(2 - iω)` (#215).
- `solve` keeps only the solutions that fit the assumptions, and solves systems
  with more unknowns than equations (#215).
- Comparisons are exact in new worksheets, as in Mathcad: `0.1 + 0.2 = 0.3` is
  false unless "Approximate equality" is on. `search` and `substr` count from 0
  unless "Text positions from ORIGIN" is on (#206).
- The mouse wheel zooms a 3D plot only when it is selected, so scrolling through
  a worksheet no longer stops at a plot and changes it. One undo takes back the
  whole zoom (#205).
- New XY plots have two bold lines through zero with an arrowhead at the
  positive end of each, and no box. If zero is out of range, the axis is at the
  edge. "Boxed" on the Plot tab still draws the frame (#198).
- Automatic plot limits are ticks (`sin(x)` goes from -1 to 1), and values right
  beside a pole no longer decide them: `1/x`, `tan(x)` and `sin(x)/x²` show their
  shape (#198).
- Plots have the color of the page and hide the page grid behind them (#198).
- New plots, tables, images and input controls are put below what is already
  there instead of on top of it, and on a new page if there is no room (#198).
- The list of symbolic keywords is short, alphabetical and shows what each one
  does. It narrows down while typing; the arrow keys and `Enter` or `Tab` choose,
  `Esc` closes it, and one click elsewhere closes it and places the cursor
  there (#187).
- Display settings, About, the table editor, links and the question before
  closing a tab share the look of the other dialogs (#187).
- Calculating no longer covers the status bar with a message (#187).
- The Ribbon is reorganised by task instead of following Mathcad Prime's nine
  tabs: Insert, Math, Text, Results, Calculate and Page. Main commands are large
  icons with a name, details are small labelled buttons, a choice between many
  shows the current one, and every command is in one place (#183, #184, #185,
  #186).
- Symbols, units, programming, symbolics and functions use the same menus as
  Operators and Calculus, in alphabetical order with the shortcut in grey
  (#183).
- The Functions panel no longer lists alternative spellings of operators such as
  `op_matrow`. Worksheets that use them still work (#185).
- Remove Last Keyword, Hide LHS and Hide Keywords are gone from the Symbolics
  menu (#183).
- A menu stays open when a text field in it is clicked, and the arrow keys and
  Escape act on an open menu instead of the worksheet behind it (#183).
- `Escape` in a math region first drops the selection; a second press leaves the
  region.
- A letter typed after a number multiplies: both `3m` and `3 m` give `3 * m`.
- A single click inside a math region edits it with the caret at the click;
  double-click selects the clicked part. Click the band around a region to
  select it without editing.
- Dragged regions land on the worksheet grid. Hold `Alt` to place them freely.
- The resize handle sits outside the region's corner instead of covering its
  content.
- `Enter` on the blank canvas moves the crosshair down one row and pushes the
  regions below it down, instead of creating an empty math region.
- In the math editor, `)` places the caret right after the group instead of
  selecting it, and text typed right after a fraction, power, group or call
  multiplies it: `(1/2)x` gives `(1/2) * x`.
- Backspace or Delete in an empty slot of an integral, sum, product or limit
  whose other bounds are filled now selects the template first; a second press
  deletes it. Filled bounds are no longer dropped silently.

### Fixed
- Mathcad `.mcdx` rich text and layout import fidelity: WPF XAML property-element
  text (`Run.FontFamily`, `Run.TextDecorations`) no longer leaks into paragraphs,
  underline decorations, paragraph margins/leading whitespace/newlines and tabs
  are kept, inline math uses WPF `TextPointer` symbol offsets instead of raw
  character indices, legacy collapsed-wrapper areas stay expanded with room for
  following titles, and literal underscores, display-only variables and variable
  labels keep their look without turning into subscripts or unit colors (#282).
- Mathcad layout fidelity for imported worksheets: math, text and rich-text
  regions are anchored on their baseline as in Prime, matrix rows use Prime's
  tighter row spacing, thin imported images keep their exact bounding box,
  XY plot legends sit in a dedicated margin below the X axis with faint
  Mathcad gridlines and cleaner tick spacing, and `%` unit overrides render as
  percentages such as `83.102 %` (#283).
- Solve blocks now evaluate in the CLI and desktop worksheets with
  case-insensitive solver keywords (`Find`/`find`, `Minerr`, `Minimize`,
  `Maximize`, `Odesolve`), top-level guess values, parameterized solve-block
  functions, complex roots from real guesses, unit-aware constraints and
  differential-algebraic constraints. Their solutions and functions propagate
  to later regions, and `.mcdx` solve-block constraints stay enabled (#279).
- Mathcad evaluator parity batch 2 (#280): boolean comparison results coerce to
  0/1 in arithmetic and nested comparisons, and chained inequalities such as
  `a <= b < c` compare each adjacent pair; range-indexed array definitions
  grow arrays, fill missing reads with zero and update enclosing arrays from
  nested program blocks; `lspline`/`cspline`/`pspline`, `linterp` and `interp`
  keep units and support two-dimensional grid splines; `regress` accepts a
  coordinate matrix for multivariate planes; `logspace` returns a dimensionless
  grid that can be scaled again; and flat rich-text constant names `NA`, `ec`
  and `R_` resolve to the built-in physical constants.
- Mathcad `.mcdx` import parity batch 2: XAML subscripted identifiers keep their
  subscript (so `I_f` no longer collides with `if`), range-variable and vector
  sums with empty upper-bound placeholders evaluate, input table columns define
  the worksheet variables and units they show, cached Excel component outputs
  import as constants with a warning, and global definitions are available
  above their region (#281).
- Mathcad `.mcdx` worksheets with empty `<placeholder/>` slots, stacked or
  multi-argument symbolic keywords (`<sequence>`), and bare display formulas
  now import cleanly. Bare and disabled math regions, including inline display
  math in text, are drawn without being calculated and no longer report
  undefined-variable errors (#271).
- Fractional and rational powers on physical quantities work like Mathcad,
  including rational dimension exponents such as `(m^2)^0.5` or
  `(Pa·m^2)^0.5`, and `sqrt`/`cbrt` keep fractional units (#273).
- `.mcdx` temperature literals written with the `scale` or `mult` operator
  (`25 °C`, `60 °F`) keep their affine conversion to Kelvin and display in
  Celsius or Fahrenheit (#273).
- Stepped ranges with units and contextual unit labels evaluate without
  creating runaway nested arrays; Mathcad's Ohm's Law worksheet finishes
  immediately, and range-indexed definitions can replace an earlier scalar
  definition (#273).
- Areas from Mathcad worksheets: their content starts below the title bar, and
  blocks below an open or closed area no longer overlap it.
- Messages about files say what is wrong in plain words, without system error
  numbers, and count correctly ("1 page") (#221).
- PDF exports use the same colours as the worksheet on screen. Solve blocks keep
  their orange tint and get a red border when they fail, and areas, input tables,
  includes, input controls, images and error messages no longer turn grey or
  change their shade. Exports always use the light colours, also when the app is
  in dark mode (#191).
- Included worksheets look the same in a PDF as on screen, with their icon, and
  their icons are easy to see in dark mode (#191).
- An equation with an error has the same red frame in a PDF as on screen. Its
  message was printed over the block below (#191).
- Links in headers and footers are blue and underlined on the canvas, as in the
  PDF (#191).
- A result with a unit written as a fraction is no longer cut off at the top and
  bottom after opening a worksheet (#212).
- `1 in` and `12 in + 1 ft` are lengths in inches instead of a parse error;
  `for i in …` and `sum(…, i in …)` still read `in` as a keyword (#212).
- The Constants menu no longer offers `G` as the gravitational constant and `N` as
  the Avogadro constant: they are the gauss and the newton. It inserts `N_A` and
  the other new constants instead (#212).
- Text in a result keeps its spaces and is no longer partly drawn as a unit
  (`"(-) Avg"`) (#219).
- Dragging the corner of an image no longer makes it grow much faster than the
  pointer moves.
- Tables no longer get 8 pt smaller when their resizing starts.
- HTML files no longer show the position of plain text blocks as text.
- A vector from a function and one written as `[1; 2]` can be added, subtracted,
  multiplied and divided: `sort(v) - v` works, and `[1; 2]·[3; 4]` is the dot
  product 11.
- A vector written as a one-column matrix takes a single index: `v := [1; 2; 3]`,
  `v[1]`.
- `(-x)^2 →` lost its parentheses and gave `-x^2`, and `atan2` had its arguments
  swapped in symbolic results (#215).
- Integrals over a pole no longer give a finite value (#215).
- The unit chosen for a result is part of the worksheet: it is saved, can be
  undone, and is read from Mathcad files and written to HTML and RTF.
- Units such as `m/s²` are shown as a fraction instead of `m·s⁻²`.
- Text boxes in headers and footers keep the width they are dragged to, and the
  text wraps inside. Shift with the left and right arrow keys changes the width
  too. The grid there is half a square of the page, also on metric paper (#197).
- Vectors and matrices with units follow the unit system of the worksheet, like
  single results: `[1 m; 2 m]` is shown in feet with USCS (#206).
- On GNOME the window has the title bar of other applications, in light and
  dark. A double click maximises and restores it, and the buttons are the ones
  set in GNOME (#189).
- Empty blocks leave nothing on paper. The hint `type math…` is no longer in a
  PDF or a print, and an equation that was emptied no longer comes back with
  its old content in a saved, HTML or RTF file (#192).
- A plot, table or text block keeps its size when it moves into or out of an
  area, and the size is saved with the file (#190).
- The result of a solve block is shown behind the solver instead of being cut
  off (#190).
- Plots in an exported PDF have the expressions and limits that are around them
  on screen, and an error is no longer printed on top of the expression (#199).
- Opening an expression of a plot and leaving it again no longer marks the
  worksheet as changed.
- Curves are never joined across a jump, however small it is (`floor(x)`), and
  steep continuous curves are not cut (#198).
- Only the new plot is selected after inserting it, no longer the block before
  as well.
- A symbolic expression that is entered again always shows the empty keyword box
  above its arrow, not only the first time (#194).
- The beginning of a symbolic keyword is no longer reported as an error while it
  is typed (#194).
- Errors for files that cannot be opened or saved name the file only once.
- The right-click menu shows the shortcuts of Math (`Ctrl+Shift+M`), Text box
  (`Ctrl+T`) and Table (`Ctrl+6`), and the tooltip of the new tab button names
  the right one, `Ctrl+Shift+N` (#196).
- An exported PDF always has the paper of the worksheet. A file without stored
  margins used to be exported on the paper chosen for new worksheets.
- `2(x+1)` and `(a+b)(c+d)` multiply instead of pulling the first factor into
  the new group.
- Operators typed inside a name or number split it at the caret: `+` in `ab|cd`
  gives `ab + cd`. In front of an operand, `-` negates it and other operators
  leave an empty slot on their left.
- A second `|` closes an absolute value instead of nesting another one, so
  `|x|+1` gives `abs(x) + 1`.
- `"` inside math starts a string, and a second one at its end closes it.
- Pasted expressions keep their structure and are undone in one step: pasting
  `a/b + c` after `1+` gives `1 + a / b + c`. Pasting over a selected side of a
  definition no longer replaces the whole definition.
- Backspace or Delete in the empty keyword slot of `→` removes only the arrow
  and keeps the statement before it.
- Text regions without an explicit size keep their line breaks when moved, and
  their box fits the text, so short labels can be placed anywhere across the
  page. Moved regions may extend past the right page edge, as in Prime (#167).
- Plot fields are readable in both themes and empty axis limits no longer cover
  the chart: their slots are outlined while the pointer is over a selected plot.
  Clicking a plot field edits it and dragging from it moves the plot (#171).
- A new text block stays inside the page margins (#172).
- Delete at the end of a name or number removes the next character of the
  expression, and no longer eats into the other side of `:=`, `≡`, `=`, `→` or
  `←` or into the next program line (#165).
- Up and Down move between the parts of a fraction, power, broken equation or
  program and keep the caret column (#166).
- Arrow keys stay in the math field being edited, also for math inside text
  regions (#168).
- The Right arrow leaves fractions, powers, groups and calls without selecting
  them. Space, Tab, Up, Down, `)`, Backspace and typed operators all work from
  that position (#170).
- Backspace and Delete remove every template from any of its empty slots:
  derivatives, matrices, comparisons, ranges, postfix and infix operators,
  symbolic keywords, program statements and both sides of definitions.
  Backspace right after an operator removes it and joins the operands, so
  `a + |b` becomes `ab` (#174).
- Deleting an empty `else`, `else if` or `on error` body keeps the filled
  bodies next to it.
- Reopening a math region with invalid source keeps the typed expression instead
  of showing an empty field, and its 2D structure returns as soon as an edit makes
  the source valid again (#169, #175).
- Leaving a text or math region collapses its selection, so the next typed
  character no longer replaces the whole region (#169, #175).
- Parse errors show unexpected characters as typed, for example
  `unexpected character: @` (#169, #175).
- Header and footer images in PDF exports sit inside their band instead of being
  shifted up and clipped (#173).
- Header and footer images are loaded once instead of being read again for every
  frame, and resizing one no longer keeps the old textures in memory (#173).
- Header and footer math is typeset in two dimensions on the page and in PDF
  exports. Math that is not complete is reported while editing instead of being
  dropped (#173).
- Opening a first-page header or footer no longer turns on "Different First
  Page"; adding content to it does (#173).

## [0.1.0-alpha] - 2026-12-23

First alpha release (`0.1.0-alpha`) of Mathcrab (`mathcrab-app` desktop
worksheet app and `mathcrab` CLI) for Linux, Windows and macOS — delivering
live 2D structural math editing, dimensional analysis with physical units,
symbolic algebra and calculus (including derivatives, integrals, limits,
series, exact quartic and higher-degree solving, assumptions, and Laplace/
Fourier/Z transforms with step and impulse functions), numerical calculus and
ODE/optimization solvers, XY/polar/contour/3D plotting, rich text with inline
math, direct `.mcdx` import, PDF/HTML/RTF export, real system font discovery,
and major evaluation and UI performance improvements. This is early alpha
software: verify results before relying on them for real engineering work.

### Performance
- Typesetting, contour and 3D surface plotting, HTML export, and `.mcrab`
  parsing were further optimized with arena-backed `.mcrab` JSON parsing,
  specialized scalar plot sampling, direct box-tree layout and reduced
  allocations (~1.3x–2.0x faster on targeted workloads, byte-identical output).
- Program loops, integrands, summands, limits, derivatives, ODE right-hand
  sides and recursive functions of real numbers run in a compiled form, and
  array elements are assigned in place instead of copying the array. Anything
  that is not a plain real number continues in the general evaluator. Results
  are bit-identical.
- Unit arithmetic, dense linear algebra (`det`, `inv`, `lu`, `qr`, `svd`,
  eigenvalues), `polyroots`, splines, FFTs and the ODE solvers are several times
  faster.
- The parser borrows from the source text and no longer re-parses nested call
  arguments, which took exponential time in the nesting depth.
- Symbolic `expand`, `factor`, `parfrac`, `simplify`, `collect` and
  `substitute` use packed monomials, 64-bit exact arithmetic and canonical-form
  detection.
- Program loops, sums and integrands run on a register machine that takes simple
  `for` loops and sums 64 iterations at a time (about 10x faster), and scalar and
  unit arithmetic evaluates about 1.8x faster. A recursive function of real
  numbers without side effects remembers the values it has already returned, so
  a definition like `fib(n - 1) + fib(n - 2)` no longer takes exponential time.
- `svd` is about 4x faster, `inv`, `lu`, `cholesky`, `cfft` and `Radau` about 2x,
  and `det`, `qr` and `eigenvals` about 1.5x on 60x60 matrices.
- Symbolic `simplify`, `expand`, `factor`, `parfrac`, `collect` and `substitute`
  are another 2x to 3.7x faster. Polynomials are sorted term lists, products
  expand in 64-bit packed form, and rewriting touches only changed terms.
- `mathcrab-bench --filter` accepts alternatives, as in `"parser|symbolic"`.

### Changed
- Exact symbolic commands now return a result for some inputs that used to fail
  with an overflow or a size-limit error.
- Eigenvectors and singular vectors of matrices larger than 16x16 may have the
  opposite sign, and dense linear algebra and FFT results may differ in the last
  digits.
- Redesigned the top chrome in Mathcrab's own style: a tab strip with folder
  tabs and an amber unsaved-changes dot, a command bar with a coral underline on
  the active Ribbon tab and a primary Calculate button, and a Ribbon with flat
  tools, segmented toggles and small-caps group labels, in light and dark.
- All chrome icons are now vector line icons painted directly by egui. The
  Ribbon drops optional labels (tooltips keep them) before anything clips, and
  scrolls sideways in very narrow windows.
- Performance: editing a worksheet only typesets and samples what the edit
  affects. Results, equations, text heights and each plot trace are reused while
  their inputs are unchanged, and expensive plot traces and contour or surface
  grids are sampled on several threads.
- Performance: rich text wraps lines with a few measurements instead of one per
  character, on the canvas and in PDF export.
- Performance: contour and surface plots build with far fewer allocations, the
  first frame no longer lays out equations twice or measures those far outside
  the window, PDF export loads its fonts once, and `.mcrab` files are read
  without copying every string.

### Removed
- The startup splash screen. The worksheet is interactive from the first frame,
  and the About dialog shows the app icon instead of the splash artwork. The
  unused splash artwork and SVG icon drawings are no longer in the repository.

### Fixed
- Symbolic `factor` returns integer coefficients (`3*x^2 + 1`, not
  `3*(x^2 + 1/3)`), and `float` keeps integer exponents and signs.
- Windows: worksheets with deeply recursive functions no longer crash the
  desktop app. Its main thread now has a 16 MiB stack instead of 1 MiB.
- Windows: saving replaces the old file in one step instead of deleting it
  first, so a failed save can no longer lose the worksheet.
- Windows: exported PDFs open when their path contains `&` or other shell
  characters, and release builds no longer open a console window.
- `READCSV`, `READPRN`, `READTEXT` and text worksheets skip the UTF-8 byte-order
  mark that Excel and Notepad write, which used to corrupt the first value.
- The `mathcrab` CLI runs file functions such as `READCSV` and `WRITECSV` inside
  the worksheet's folder, and applies the worksheet's `ORIGIN`, `TOL` and `CTOL`.
- Enter in the Find field goes to the next match (Shift+Enter to the previous
  one), and Enter in the Replace field replaces the current match. A match
  outside the visible part of the worksheet scrolls into view.
- The recovery notice says how long ago the snapshot was saved instead of
  showing raw Unix seconds.

### Added
- Symbolic calculus and solving (WP-30). Derivatives, partial derivatives,
  definite integrals and limits followed by `→` are carried out exactly, also
  inside larger expressions and worksheet functions. `integrate(f, x)` gives an
  antiderivative.
- The keywords `solve` (polynomial, rational, radical and transcendental
  equations, systems, and the modifiers `fully`, `all`, `real` and `complex`),
  `series` (Taylor and Laurent), `limit`, `rewrite`, `confrac`, `laplace`,
  `fourier`, `ztrans` and their inverses `invlaplace`, `invfourier` and
  `invztrans`. What has no closed form is reported as an error.
- `,` and `=` on the symbolic arrow type keyword arguments (`solve, x` and
  `series, x = 1, 4`).
- HTML and RTF export show symbolic results, and `mathcrab run` uses earlier
  worksheet definitions in symbolic statements, like the desktop app.
- `solve` finds the roots of polynomials of any degree. Quartics are exact, also
  with symbolic coefficients. From degree five on, roots that need more than
  simple radicals are decimals.
- `factor` and `parfrac` split polynomials completely over the rationals, such
  as `x^4 + 4` into two quadratics.
- Integrals of all rational functions with numeric coefficients, such as
  `1/(x^4 + 1)`, and of rational functions of sine and cosine, such as
  `1/(2 + cos(x))`, also across the poles of the half-angle tangent.
- `assume` applies to the integrals and limits inside the expression, so
  `∫ exp(-a*x)` from 0 to ∞ with `assume, a > 0` gives `1/a`. When a result
  depends on an unknown sign, the error names it.
- The unit step `Φ(x)`, the Dirac impulse `Δ(x)` with derivatives `Δ(n, x)`, and
  the Kronecker delta `δ(m, n)` in symbolic derivatives, integrals and limits,
  and in the Laplace, Fourier and Z transforms and their inverses. `Δ` exists
  only in symbolic evaluation, and a worksheet's own `Φ`, `Δ` or `δ` comes first.
- A third page in `symbolic_algebra.mcrab` shows these.
- The Text Formatting font list shows the fonts installed on this computer
  (Linux, Windows and macOS), with a search field, instead of a fixed list of
  Windows names.
- `mathcrab-bench`: performance benchmarks for startup, parsing, evaluation,
  symbolics, document I/O, layout, plotting and whole worksheets, with JSON
  reports and `--compare` against an earlier run (see `docs/benchmarking.md`).
- Round-2 Mathcad Prime 12 parity pass on editing: `Space` selects from the
  leaf under the caret outwards, `Tab` in the last matrix cell appends a row, a
  comma in a matrix cell starts a step range, and `Enter` places the next region
  one grid step below the last one (staying inside a solve-block band).
- XY plots sample a defined range or vector named on the x axis, and 3D and
  contour plots accept a bare function name (`f` for `f(x, y)`).
- `[a, b;]` writes a one-row matrix, so `Aᵀ` of a column vector is a row and a
  1×n matrix keeps its shape after editing, saving and reopening.
- P1/P2 Mathcad Prime 12 UX overhaul: blank-canvas math shortcuts now create
  and focus a math region (`Ctrl+M` 1×1 matrix, `Ctrl+\` nth root,
  `Ctrl+Shift+I` integral, `Ctrl+Shift+4` summation, `Ctrl+.` symbolic arrow),
  plus Prime-remapped shortcuts (`Ctrl+T` text box, `Ctrl+Shift+T` text block,
  `Ctrl+4` polar plot, `Ctrl+6` input table, `Ctrl+7` solve block,
  `Ctrl+Shift+A` collapsible area, `Ctrl+Shift+P` π in math / Page Setup
  outside, `Ctrl+Alt+E` export all pages, `Ctrl+Shift+N` new tab, `F2` All
  Functions, `F9` recalculate, `Ctrl+Minus` subscript, `Ctrl+Shift+Z` ∞ in
  math edit with `Ctrl+Y` redo).
- `Ctrl+A` region selection plus region clipboard copy/cut/paste
  (`Ctrl+C`/`Ctrl+X`/`Ctrl+V`) with fresh nested ids, page clamping and a
  single undoable structural transaction.
- `None` unit-system option in the Math `Units` and Calculation `Unit System`
  menus, persisted with the worksheet.
- Symbolic evaluation now seeds upstream worksheet scalar definitions and
  expands user-defined function calls; choosing a symbolic keyword from the
  palette makes the next typed token its argument (for example `parfrac(x)`).
- Direct `.mcdx` open in the desktop app (`File → Open`, CLI argument and
  drag-and-drop) as an unsaved worksheet with a non-blocking conversion-warning
  banner, full `math50`/`worksheet50` import coverage (calculus, programming,
  symbolic keywords, matrices, units, solver nodes, rich text with inline math,
  XY/polar/contour/3D plots, areas, images, input tables, solve blocks,
  includes, headers/footers and calculation/presentation settings), and
  self-contained HTML5/MathML/SVG and RTF 1 export through `File → Export` and
  `mathcrab convert`.
- Single-surface 2D structural math editor (`StructEditor`) replacing linear text boxes
  in math regions, with Mathcad-style keyboard shortcuts (`:` define, `=` evaluate, `/`
  stacked fraction, `^` superscript power, `\` square root, `Ctrl+\` nth root, `Ctrl+G`
  Latin-to-Greek toggle, `Ctrl+M` matrix, `Space` structural selection expansion).
- Tabbed Mathcad-style Ribbon (`Math`, `Matrices/Tables`, `Math Formatting`,
  `Text Formatting`, `Plots`, `Document`, `Calculation`) with Operators, Greek
  Symbols, and Engineering Units palettes plus live number formatting controls
  (General, Decimal, Scientific, Engineering with multiples-of-3 exponents,
  precision, derived SI unit simplification, and Unicode superscript exponents).
- `Matrices/Tables` and `Math Formatting` Ribbon tabs with a visual `M × N` matrix
  picker, matrix row/column editing, matrix/vector operators, per-region result
  formatting overrides (number style, fractions/mixed numbers/percent, radix,
  complex/polar display, thresholds, matrix display options and identifier label
  styling), plus expanded 2D structural editing for calculus, programming blocks,
  symbolic `→` evaluation and live 2D matrix/vector result layouts.
- Rich-text authoring workflow: the two-row `Text Formatting` Ribbon tab (font
  family/size, Bold/Italic/Underline/Strikethrough/Subscript/Superscript, font and
  highlight color pickers, Left/Center/Right/Justify alignment, Bullet/Numbered
  lists, indent +/-, Normal/Title/Heading 1-3 presets and Clear Formatting),
  multi-style run editing with proportional glyph metrics, `Ctrl+B`/`Ctrl+I`/`Ctrl+U`
  shortcuts, hyperlinks (`Ctrl+K`) with a validation dialog, inline live evaluated
  embedded math (`Ctrl+Shift+M`) editable on the paragraph baseline, Find & Replace
  (`Ctrl+F`/`Ctrl+H`) across text regions, rich-text runs, embedded math and math
  identifiers/strings with match highlighting and undoable Replace All, and vector
  PDF export of styled rich text, lists, links and inline embedded math.
- 2D Contour plots (`mathcrab-plot/src/contour.rs`): `z = f(x, y)` or `M×N` matrix grids, marching-squares isolines, filled color bands, automatic/custom levels, value labels, and color bar legend, with `Plots` Ribbon toggles (`Fill`, `Labels`, `Colorbar`) and `Ctrl+5`.
- Interactive 3D surface/mesh/scatter plots (`mathcrab-plot/src/plot3d.rs`): `f(x, y)` surfaces, parametric surfaces/curves, `CreateMesh`/`CreateSpace` results, matrix heightfields, `M×3` scatter data, orthographic/perspective projection, yaw/pitch/zoom orbit (mouse drag) and scroll zoom, depth-sorted shaded/wireframe quads, 3D axes/ticks, colormap/colorbar controls, and `Ctrl+3`.
- `CreateMesh` and `CreateSpace` built-ins for 3D plot data, plus vector PDF export of contour/3D polygons and `.mcrab` persistence (v0 backward compatible) for contour/3D options and camera state.
- Document and Calculation Ribbon workflows: multi-document tabs
  (`Ctrl+T`/`Ctrl+W`/`Ctrl+Tab`), headers and footers in the canvas and PDF export,
  Page and Draft views with page-boundary scratch gutter, collapsible areas, region
  align/separate arrangement, input tables, images and solve blocks,
  calculation settings (`ORIGIN`, `TOL`, `CTOL`, random seed, unit systems,
  auto-calculation), and first/previous/next/last error tracing.
- Derived SI unit simplification (e.g. `m·kg·s^-2` → `N`) and inline display-unit
  conversion slot after `=` in evaluation regions.
- Centered worksheet page canvas with Mathcad-style bold-italic navy unit styling and
  defined-variable shadowing.
- Unicode and Greek identifier support (`π`, `α`, `Ω`, `°`) in `.mcrab` serialization and
  autosave, extended to `℃`/`℉`.
- Mathcad temperature-interval units `Δ°C`/`Δ°F` (and Unicode `Δ℃`/`Δ℉`
  spellings), the `R` Rankine alias, and Unicode Celsius/Fahrenheit aliases
  `℃`/`℉` in units, core identifiers, parser lexing, and `.mcdx` import.
- `.mcdx` importer support for stepped and plain ranges, complex/imaginary
  numbers, strings, parentheses, `provenance`/result metadata, `unitedValue`
  unit monomials (including affine temperatures and scaled/powered units),
  comparisons/logical operators, identifier function application with
  `sequence` arguments, function definitions in both `function`/`boundVars`
  and `apply`-target forms, and `eval`-wrapped definitions.
- Numeric calculus operators and callable built-ins: derivatives and partial
  derivatives (orders 0–5 via unit-aware Ridder/Richardson), definite and improper
  integrals (adaptive G10/K21, Romberg, and infinite-domain quadrature), two-sided/left/right
  limits, summations/products, and gradients, plus callable `deriv`, `integral`,
  `romberg`, `limit`, `limitleft`, `limitright`, `gradient`, and `∞` support with
  `TOL` convergence control.
- Focused Mathcad-source regression suites and an audit report in
  [`docs/mathcad-source-audit.md`](docs/mathcad-source-audit.md).
- Standard-library part 2 function families: descriptive statistics and
  combinatorics, probability distributions with `rnd`/`Seed`, interpolation,
  regression and smoothing, Fourier transforms, windows, and signal analysis,
  with Functions-browser metadata and Mathcad Prime 12 descriptor layouts.
- Functions Browser and Input/Output Ribbon workflows: the nine-tab Prime 12
  Ribbon order (`Math`, `Input/Output`, `Functions`, `Matrices/Tables`, `Plots`,
  `Math Formatting`, `Text Formatting`, `Calculation`, `Document`), categorized
  function dropdowns and a searchable `All Functions` side panel backed by the
  core `FunctionDoc` registry with one-click `name(▯, …)` template insertion,
  sandboxed worksheet-relative `mathcrab-io` access (`READCSV`, `WRITECSV`,
  `READPRN`, `WRITEPRN`, `APPENDPRN`, `READTEXT`, `WRITETEXT`, `READEXCEL`,
  `WRITEEXCEL`, `READ_IMAGE`), Include Worksheet regions with status/warnings,
  cycle detection and reload, and persistent interactive `Slider`, `CheckBox`,
  `ComboBox`, `TextBox` and `RadioButton` input controls with live
  recalculation, undo/redo and vector PDF control-card export.

### Changed
- More of the brand-orange accent, used sparingly: the selection box, active
  region frame, caret, placeholders, solve-block bands, table headers, hovered
  and open Ribbon buttons, the zoom slider and a hairline under the Ribbon tabs.
  Units stay navy and errors stay red.
- Math typesetting follows Prime more closely: fraction bars and matrices sit on
  the math axis next to `=` and `:=`, scripts attach to the corner of tall bases,
  delimiters grow around their content, and the symbolic arrow stretches under
  its keywords.
- Hexadecimal, octal and binary results use Prime's suffix form (`0ffh`, `100o`,
  `1010b`, `0ff.8h`) instead of `0xFF`.
- Symbolic results print sums in Prime's term order (`b² + 2·a·b + a²`).
- Typing `"` on the page starts a rich text region, so inline math works in it.
  An inline equation that fails shows a compact `= ?`, and its result is typeset
  like any other result on screen and in PDF.
- Error messages appear only under the selected region; other failing regions
  keep their red outline and tooltip.
- `Ctrl+=`, `Ctrl+-` and `Ctrl+0` no longer rescale the whole window.
- Scrolling stops at the first and last page, and narrow windows shorten the
  Undo, Redo, Calculate and Shortcuts buttons so every Ribbon tab stays visible.
- The showcase worksheets have page margins and headings that fit their pages.
- Ribbon now uses a fixed-height grouped strip with section footers across all
  nine tabs and compact typography so every control stays visible at 1280px
  and 1440px without moving the worksheet when switching tabs.
- Canvas pointer gestures follow Prime: plain primary drag on page space starts
  a rubber-band marquee selection, while middle-button drag or Space + primary
  drag pans; selection clears after Enter commits and advances, and newly
  created empty math regions are pruned on Esc or click-away.
- Failing evaluations show a compact single-line error clipped to the region
  with a red region outline, keep the trailing `=` visible after commit, include
  the full error on hover and in the accessible description, and clear stale
  status notices when error navigation jumps to a failing region.
- Numeric comparisons now follow Mathcad's default `5e-13` fuzzy equality and
  ordering band; pure imaginary values order by imaginary part, mixed complex
  ordering remains an error, and strings use ordinal ordering.
- Default ranges choose their step sign from endpoint order for plain
  dimensionless values (so `5..0` counts down), use Mathcad's range count
  formula, and interpolate exact endpoints for ascending non-integer steps;
  ranges with units require an explicit step.
- `mod` follows Mathcad `mcmod` (sign of dividend, roundoff/small-residue
  snapping, significance loss); `atan2(x, y) = arg(x + yi)` and `atan2(0, 0)` is
  a domain error; negative real powers with exponent `0.5` produce an exact
  imaginary root; power results above `1e307` report overflow.
- CLI display of `.mcrab`/`.mcdx` results honors worksheet precision,
  unit-visibility, derived-SI simplification, and Unicode exponents like the
  desktop app.
- `.mcdx` coordinates and sizes are converted from WPF DIPs (96/in) to
  document points (72/in).

### Fixed
- Choosing a font for text now changes how it looks on the canvas, how it wraps
  and how it exports to PDF. Before, only the name was saved. A font that is not
  installed keeps its name in the file and is shown in a similar font.
- Text in different fonts on one line, and text next to inline math, now share
  one baseline.
- The structural editor keeps typed parentheses and strict comparisons when a
  region is committed.
- `F2` focuses the function search and `Enter` inserts the best match.
- Text typed into a dialog or search field no longer leaks into the worksheet.
- `transpose` turns a vector into a 1×n matrix and back.
- Functions such as `min(…)` and the transpose `T` are no longer coloured as
  units.
- Local variables of a program stay italic while the program is incomplete.
- Paragraphs with a named style use its size and weight on screen and in PDF.
- PDF headers, footers and inline equations are spaced with real font metrics.
- Solve Block PDF export draws the container bands once and renders nested
  guess/constraint/solver math regions exactly once from the worksheet display
  list, removing duplicated child equations.
- Symbolic evaluation results now respect upstream worksheet definitions and
  function expansion, and identifier `_` suffixes render as true subscripts in
  the structural editor and layout engine.
- Mathcad Prime 12 math typography across the worksheet and vector PDF:
  bundled Liberation Serif regular/italic/bold/bold-italic faces (with a
  Noto Sans Math symbol fallback) render math in crisp serif while UI chrome
  stays sans; physical units, constants and keywords use Mathcad Prime-style
  bold-italic dark navy/green label styling, and scalar, matrix, symbolic and
  PDF results share consistent dark ink.
- Single unified 2-D layout between active structural editing, committed
  regions and PDF export: explicit grouping parentheses are preserved, `()`
  and matrix `[]` delimiters stretch cleanly around fractions and tall/matrix
  content in both modes, superscripts add italic kerning (`M⁻¹`), and spacing
  no longer jumps across `:=`, `=`, `→`, `(a + b)²` or operators when editing
  ends.
- Scientific and fraction results are typeset in 2-D: `(2.207 · 10³) J`
  scientific mantissas/exponents and parentheses before units, stacked
  `3/8` fractions and mixed numbers (`1 1/4`) in scalar and matrix results on
  screen and in PDF.
- Bare expressions typed without a trailing `=` no longer auto-evaluate or
  show a phantom result (`3/4` stays `3/4`); an explicit `=` or a persisted
  `.mcrab` evaluation region still evaluates and displays its result.
- Rich text inline embedded math is now edited live with the real 2-D
  structural math editor (`StructEditor`) directly on the paragraph baseline
  instead of a raw ASCII source field (`x^2= = 9`); typing `x^2=`, `a/b=` and
  `Ctrl+G` renders and edits crisp 2-D math with a single `=` and live
  evaluation, refreshing when committed or when upstream variables change.
- The `Text Formatting` Ribbon `A Color` and `Highlight` pickers now show
  visual Mathcad-style color swatch grids with hover color names/tooltips and
  `Automatic` / `No Highlight` actions instead of plain word lists.
- Hyperlink dialog: pressing `Enter` in the address or display-text field now
  submits (inserts/updates) the link, while `Esc` cancels cleanly; Find &
  Replace highlights paint above text highlight backgrounds with vivid amber
  fill/outline for every match and a bold orange fill/border for the active
  current match.
- Double-clicking a Rich Text region now enters editing with the caret placed
  accurately at the clicked character (or inside an inline embedded math box);
  double-clicking inside an already-editing region selects the clicked word,
  and rich-text edit/undo transactions no longer record transient caret or
  inline-edit mode changes.
- Incomplete inline embedded math now preserves its full 2-D placeholder tree
  across `Esc`, click-away, re-entry and save/reopen instead of collapsing to
  the last valid AST; color swatches stay legible in light and dark UI themes
  and Find highlights current matches clearly over yellow text highlights.
- P0 container, placeholder and program-navigation blockers:
  - Incomplete structured math expressions now keep their full 2D tree and
    placeholder slots across commit/Esc/click-away/re-open and undo/redo
    (integrals, derivatives, roots, matrices and unfinished program blocks no
    longer collapse to a stale last-valid AST or show `unexpected character ▯`);
    empty slots render as clean Mathcad-style dashed placeholder boxes.
  - Solve Blocks are real editable containers with unclipped vertical
    `Guess Values` / `Constraints` / `Solver` bands. Users can click a band to
    type real 2D math regions (`x := 1`, equality constraints `x^2 = 9` /
    `x^2 == 9`, inequality constraints `x <= 5` / `x >= 0`, `Find(x) =`,
    `Minerr`, `Minimize`, `Maximize`, `Odesolve`), add/edit/delete multiple
    guesses and constraints, evaluate live with `mathcrab-core`, undo/redo, and
    save/reopen the block and its children.
  - Collapsible Areas are real containers: insertion avoids overlapping existing
    regions or wraps the selection, typing inside an expanded area creates child
    regions, dragging regions into/out of an area adopts/detaches them, the
    header shows a real child count and `−`/`+` collapse toggle, collapsing hides
    children and shifts downstream regions cleanly while children keep evaluating
    in reading order, and children persist in `.mcrab`.
  - Programs can be continued after `for`/`while`/`if`/`try` bodies from the
    keyboard (`Right`/`Down`, `Shift+Enter`, Space+Enter, Enter on an empty inner
    line, and Backspace deleting empty placeholder lines without dropping the
    enclosing loop), and program rendering now uses Prime 12's double/nested
    vertical bars (including PDF export), `for i ∈ 1..n`, and variable-styled
    local program variables such as `s`.
- Mathcad-style plot regions: unselected plots now show borderless typeset trace
  and X-axis expressions with no empty `min`/`tick`/`max` form boxes, custom
  Y/r limit expressions outside the chart border, and a full
  width chart canvas; selected plots expose compact inline axis-limit edit fields
  near the axis ends; `Tab`/`Shift+Tab` cycle through plot fields instead of
  leaving for app chrome; `Ctrl+G` converts Latin letters to Greek in plot fields
  (and polar traces accept both `theta` and `θ`); the Legend toggle renders a
  visible swatch legend for named and unnamed traces in screen and vector PDF
  output; plot hover dots/readouts snap to the nearest trace sample; Add Trace
  focuses the new expression; polar angular ticks use 30° steps with non-overlapping
  labels; and 3D surfaces/meshes/scatter geometry clip to the plot canvas with
  collision-free axis labels when zoomed.
- `.mcrab` v0 now round-trips every math AST node, so worksheets containing
  global definitions (`≡`), symbolic evaluation with keyword/modifier stacks
  (`→`), calculus operators (`d/dx`, `∫`, `∑`, `∏`, `∇`, limits), and program
  blocks save and reload cleanly while keeping existing canonical files
  byte-identical. All new nodes are strictly field- and type-validated.
- Default result formatting uses Mathcad Prime 12's `ResultFormat` defaults
  (`General`, 3 decimal places, exponential threshold 3) for scalars and
  matrix/vector cells: `735.75 N` stays fixed while `2207 J` displays as
  `2.207 × 10³ J`. Matrix cells honor the active worksheet or per-region
  `ResultFormat` precision instead of a legacy significant-digit setting.
- Matrix and vector Fraction cells convert the exact stored value with
  continued-fraction rational approximation instead of rounding to decimals
  first, so `-2/3`, `-4/3`, and `1/6` display as `-2/3`, `-4/3`, and `1/6`
  (and as mixed numbers when Mixed is enabled).
- WP-40 math formatting and 2D result polish: Math Formatting results now use
  Mathcad Prime's shortest-decimal half-away-from-zero rounding and Unicode
  superscript scientific/engineering exponents (`12.35 × 10³`, `1.235 × 10⁴`);
  matrix row/column indices render muted, smaller, and outside the brackets
  (vertical column headings, Mathcad Prime `VisualMatrixNode` styling);
  `Ctrl+Shift+~` global define, `Ctrl+Shift+Enter` equation break, and live
  symbolic keyword autocomplete with partial-prefix replacement.
- Standard-library part 2 parity details: spline, `regress`, B-spline and `loess`
  descriptor formats and `interp` decoding; `medsmooth` end contraction, odd-window
  validation, and rectangular clipping; `fftshift` even-length shift; `stderr`
  dimension retention; complex `skew`/`kurt`; vectorized `cnorm`/`rnd`; and
  combination/permutation domain checks.
- Proportional font metrics for text regions, eliminating caret drift.
- Complex multiply/divide/square-root no longer overflow or underflow at
  extreme finite magnitudes; infallible `Dimension` operators no longer panic.
- Mathcad customary units use exact reference-derived factors (`slug`, `psi`,
  `psf`, `hp`); `psf` no longer uses a rounded literal.
- `.mcrab` validation shares the parser/core Unicode identifier rule
  (including `℃`/`℉`) and round-trips those names.
- Renderer no longer displays `-0` for negative zero AST literals and
  parenthesizes logical-`Not` power bases.
- Document/Calculation UX details: Draft View renders pages continuously without
  inter-page gaps, PDF headers/footers stay inside page margins, toggling Auto
  Calculation preserves current results, disabled area children remain visible
  (dimmed), area children can be edited/saved, image resize preserves aspect ratio
  on vertical drags, and header/footer paths handle both POSIX and Windows paths.
- `.mcdx` import and HTML/RTF export parity fixes: imported `left`/`top`
  coordinates are mapped from body-relative DIPs to page-local points with
  worksheet margins and continuous multi-page `top` values; borrowed page
  margins (`margin-type`, `page-margin`) participate in layout and export;
  WPF `FontSize` DIPs convert to points and inherit from `FlowDocument`/
  `Section`; rich-text placeholders and `text-caret-position` symbol offsets
  replace the one-space placeholder run; `fieldText` templates are decomposed
  while ignoring cached rendered values; compound unit names (`km/h`,
  `ft·lbf`) import with warnings and still serialize; text/rich-text wrapping
  prefers word boundaries; HTML MathML parenthesizes precedence, renders
  second derivatives and matrix transpose/inverse as valid MathML, and lays
  out area/solve-block children in flow; RTF uses valid header/footer groups,
  context fields and balanced groups; HTML/RTF export evaluates with worksheet
  `ORIGIN`/`TOL`/`CTOL`/`rand_seed`; and GUI PDF export no longer offsets
  page-local regions by margins a second time.

## [0.1.0] - 2026-12-21

First usable release: a desktop worksheet app (`mathcrab-app`) and a command-line
evaluator (`mathcrab`) for Linux, Windows and macOS. This is early software: check
results before relying on them for real engineering work.

### Added

#### Desktop app (`mathcrab-app`)
- Worksheet editor built on egui/eframe, with a Mathcad-style page: a 12 pt grid inside
  the margins, borderless regions, and results shown inline on the expression baseline
  (`√16 = 4`). Errors appear on a red line below the region.
- Math regions edited as linear text with live typeset display, math templates,
  caret/selection, clipboard and IME input, and inline diagnostics. Text regions.
- Click-and-type insertion on the grid; create, move, resize, duplicate and delete
  regions; add and remove pages.
- Incremental, dependency-aware recalculation with stale, pending and error states.
- One undo/redo history for both structural and text edits.
- Open and save native `.mcrab` worksheets, autosave with recovery, and recent files.
- Vector PDF export (page ranges, deterministic output, bundled Liberation Sans fonts)
  and printing through the system print queue (`lp` on Linux/macOS, the PowerShell
  `Print` verb on Windows).
- Page setup (Letter/A4, orientation, margins), light/dark/system theme, reduce-motion,
  keyboard-only operation and AccessKit accessibility roles.
- Mathcrab's own visual identity: app icon, splash screen, About dialog, a UI icon set
  and the Inter UI font. Linux `.desktop` entry and `.mcrab` MIME type in
  `packaging/linux/`.

#### Command line (`mathcrab`)
- Evaluate plain-text and `.mcrab` worksheets, or a single expression with `-e`.
- `run`, `check` and `import` subcommands with text or JSON output.
- Read-only import of `.mcdx` worksheets, and `convert` from `.mcdx` to `.mcrab`.

#### Calculation engine
- SI dimensional analysis on every operation; a full unit catalog with prefixes,
  imperial units, display-unit conversion and affine temperatures.
- Values: real and complex numbers, booleans, strings, vectors, matrices and range
  variables.
- Built-in functions (`sin`, `cos`, `sqrt`, `cbrt`, `ln`, `log`, `exp`, `atan2`, `min`,
  `max`, …), constants (`pi`/`π`, `e`) and user-defined functions with lexical scoping.
- Linear text parser with definitions (`:=`), evaluation (`=`) and implicit
  multiplication.
- Structured math layout engine (`mathcrab-render`).
- Versioned, diff-friendly `.mcrab` worksheet format (RFC 0002).

#### Project
- Cargo workspace: `units`, `core`, `parser`, `document`, `render`, `cli`, `app` and
  `testkit` crates.
- RFC 0001–0004 design documents, the rewrite plan and the conformance test
  specification pack, with conformance suites for units, values and operators,
  evaluation/arrays/functions, the parser, render layout, `.mcrab` and `.mcdx`
  documents, the CLI, the desktop app, and the testkit.
- `mathcrab-testkit`: deterministic generators and round-trip harnesses.
- Release workflow that builds Linux, Windows and macOS archives (see
  [`docs/release.md`](docs/release.md)).

### Known limitations
- Math is typed as linear text; structural (2D) math editing comes later.
- No plots, solve blocks or symbolic evaluation yet.
- The desktop app opens `.mcrab` only; convert `.mcdx` files with `mathcrab convert`.
- Release binaries are unsigned and have no installers. See
  [`docs/release.md`](docs/release.md#limitations).

[Unreleased]: https://github.com/LPuehringerStudent/Mathcrab/compare/v0.1.0-alpha...HEAD
[0.1.0-alpha]: https://github.com/LPuehringerStudent/Mathcrab/releases/tag/v0.1.0-alpha
[0.1.0]: https://github.com/LPuehringerStudent/Mathcrab/releases/tag/v0.1.0
