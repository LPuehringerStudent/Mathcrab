# Units and Quantities Conformance Spec

- **Status:** Active
- **Area:** units
- **Rust target:** `mathcrab-units`
- **Authority:** RFC 0001 §2/§4, `crates/mathcrab-units/src/lib.rs`, existing
  unit tests; this file defines the test obligations.

## Public API contract

- `Dimension` stores exponents in base order:
  **length, mass, time, electric current, thermodynamic temperature, amount of
  substance, luminous intensity** (`m, kg, s, A, K, mol, cd`). Exponents are
  kept on Mathcad's rational `1/60000` grid; `Dimension([i8; 7])` constructs
  integer exponents and `checked_powf` / `checked_pow_ratio` produce rational
  ones such as `m^0.5`.
  - Constants: `DIMENSIONLESS`, `LENGTH`, `MASS`, `TIME`, `CURRENT`,
    `TEMPERATURE`, `AMOUNT`, `LUMINOSITY`.
  - `is_dimensionless()` is true exactly for all-zero exponents;
    `integral_exponents()` and `is_integral()` report whole-number exponents.
  - `checked_mul`, `checked_div`, `checked_powi` return `None` when any
    component would overflow `i8`; they must not wrap or panic.
    `checked_powf` and `checked_pow_ratio` round each scaled exponent to the
    nearest `1/60000` step and return `None` on overflow or non-finite powers.
  - `powi` multiplies every exponent by `n`, saturating at `i8` bounds; the
    infallible `Mul`/`Div` operators also saturate to avoid panics/wraps.
    Fallible evaluation paths use `checked_*` and surface `DimensionOverflow`.
  - `Display` joins non-zero components in base order with `·`, omits `^1`,
    uses integer or decimal exponents otherwise, and returns `""` for
    dimensionless. Example: `m·kg·s^-2`.
- `Quantity { value: f64, dim: Dimension }` stores a coherent SI base value.
  - `Quantity::new`, `Quantity::scalar`.
  - `Quantity::from_unit(value, symbol)` multiplies by the resolved linear
    factor (or the affine scale-only factor for affine symbols) and returns
    `UnitError::UnknownUnit` for unknown symbols.
  - `Quantity::to_unit(symbol)` divides by the factor and returns
    `UnitError::UnknownUnit` or `UnitError::IncompatibleDimensions { expected,
    found }` when dimensions differ.
  - `convert(value, from, to)` is `from_unit` followed by `to_unit`.
- `UnitError` variants are `UnknownUnit(String)` and
  `IncompatibleDimensions { expected, found }`; implement `Display` and `Error`.
- `UnitScale`:
  - `Linear(f64)`: `to_si(x) = x * factor`, `from_si(si) = si / factor`.
  - `Affine { scale, offset }`: `to_si(x) = x * scale + offset`,
    `from_si(si) = (si - offset) / scale`.
  - `is_affine()` and `scale_factor()` (scale only for affine).
- `UnitInfo` fields: `symbol`, `name`, `factor`, `dimension`, `dim`, `affine`,
  `scale`, `prefixable`. `dim` equals `dimension`; `factor` is the linear
  conversion factor per SI base unit (scale only for affine units).
- `lookup_unit_info(symbol)`, `lookup_unit(symbol)`, `unit_symbols()`.
- `lookup_constant(symbol)`, `physical_constants()` and
  `dotted_constant_name(name)`; see [Physical constants](#physical-constants).

## Prefix and symbol rules

- Prefixes and powers: `da` 10¹, `Y` 10²⁴, `Z` 10²¹, `E` 10¹⁸, `P` 10¹⁵,
  `T` 10¹², `G` 10⁹, `M` 10⁶, `k` 10³, `h` 10², `d` 10⁻¹, `c` 10⁻²,
  `m` 10⁻³, `µ`/`μ`/`u` 10⁻⁶, `n` 10⁻⁹, `p` 10⁻¹², `f` 10⁻¹⁵, `a` 10⁻¹⁸,
  `z` 10⁻²¹, `y` 10⁻²⁴.
- Exact symbol lookup wins over prefix splitting. Examples: `m` = metre,
  `min` = minute, `Pa` = pascal, `T` = tesla, `P` = poise, `cd` = candela,
  `kg` = exact kilogram (not kilo-gram split).
- Prefixes apply only when the remaining suffix is a complete **prefixable**
  unit symbol. Reject bare prefixes and non-prefixable bases: `"M"`, `"kkg"`,
  `"kmin"` → `None`.
- Both micro spellings `µ` (U+00B5), `μ` (U+03BC), and ASCII `u` resolve to
  factor 1e-6; test prefixed symbols such as `µs`, `μs`, `us`, `mg`, `µg`,
  `Mg`, `km`, `mm`, `kPa`, `MHz`, `daN`, `mL`.
- Prefixing is never applied to affine units (`m°C`, `mdegF` etc. unknown).
- Symbols are case-sensitive.

## Built-in catalogue

The catalogue must include at least these canonical symbols (case-sensitive):

- SI base: `m`, `kg`, `gm` (1e-3 kg; prefixed as `mg`, `µg`), `s`, `A`, `K`, `mol`, `cd`.
- SI derived: `Hz`, `N`, `Pa`, `J`, `W`, `C`, `V`, `F`, `Ω`, `ohm`, `S`, `Wb`,
  `T`, `H`, `lm`, `lx`, `Bq`, `Gy`, `Sv`, `kat`.
- Accepted metric: `L`/`l` (0.001 m³), `bar` (1e5 Pa), `min` (60 s),
  `hr` (3600 s).
- Angles: `rad`, `sr` (dimensionless), `deg`/`°` (π/180), `grad` (π/200),
  `rev` (2π).
- Imperial / US customary: `in`, `ft`, `yd`, `mi`, `nmi`, `lb`/`lbm`, `oz`,
  `slug`, `ton` (short), `tonne`, `lbf`, `psi`, `psf`, `BTU`, `hp`, `gal`,
  `fl_oz`.
- CGS: `dyn`, `erg`, `Gal`, `Ba`, `P`, `St`.
- Mathcad catalogue names without metric prefixes (#212):
  - length and area `Angstrom`, `a₀`, `cubit`, `furlong`, `Smoot`, `barn`;
    mass, time and rate `gm`, `fortnight`, `Hza` (2π/s), `katal`;
  - force `dyne`, `kgf`, `tonnef`, `kip`, `ozf`, `tonf`; force per length `plf`,
    `klf`, `kpi`; force per volume `pcf`, `pci` (pound-force, as in Mathcad);
    pressure `ksf`, `in_Hg`;
  - energy `Btu`, `BTU15`, `CBTU`, `IBTU`, `mBTU`, `tBTU`, `cal15`, `cal20`,
    `dcal` (4185.5 J), `mcal` (mean, not milli), `tcal`; torque `ft·kip`,
    `in·kip`, `in·lbf`, `in·ozf`; power `bhp` (boiler), `ehp`, `hhp`, `hpUK`,
    `mhp`;
  - flow `gpm`, `cfm`, `mgd`; viscosity `poise`, `stokes`; `G` (gauss), `Oe`,
    `c`, `μ₀`, `ε₀`.
- `DMS`, `FIF` and `hhmmss` scale a number by their leading field (degree, foot,
  hour), so they work as linear units. Their string and vector forms and the
  formatted display belong to #213.
- `¤` (base currency) is a dimensionless count of 1: `Dimension` has no money
  exponent, unlike Mathcad, so mixing `¤` with plain numbers is not an error.
- Temperature: `K` (linear), `degR`/`°R`/`R` (5/9 K linear), Mathcad explicit
  interval symbols `Δ°C`/`Δ℃` (1 K linear) and `Δ°F`/`Δ℉` (5/9 K linear), and
  affine point metadata for `degC`/`°C`/`℃` and `degF`/`°F`/`℉`.

Key dimension/value checks:

| Symbol | SI value / dimension check |
|---|---|
| `N` | 1, `m·kg·s^-2` |
| `Pa` | 1, `m^-1·kg·s^-2` |
| `J` | 1, `m^2·kg·s^-2` |
| `W` | 1, `m^2·kg·s^-3` |
| `V` | 1, `m^2·kg·s^-3·A^-1` |
| `Ω`/`ohm` | 1, `m^2·kg·s^-3·A^-2`; equals `V / A` |
| `F` | dimension `C / V` |
| `T` | dimension `Wb / m^2` |
| `L` | 1e-3, `m^3`; `mL` = 1e-6 |
| `bar` | 1e5 Pa dimension |
| `ft` | 0.3048 m; `in` = 0.0254 m; `ft + 12 in` = 0.6096 m |
| `psi` | 6894.757293168… Pa dimension |
| `deg` | π/180, dimensionless |
| `degR` | 5/9 K, linear temperature |
| `dyn` | 1e-5 N dimension |

## Physical constants

`lookup_constant` covers `c`, `ℏ`, `e_c`, `μ_0`, `ε_0`, `m_u`, `N_A`, `σ`, `R_∞`
and `Φ_0` with the values of the Mathcad Prime 12 reference (CODATA 2022 where a
constant is measured).

- Constants evaluate to their SI value and are never used as a display unit.
  `c`, `μ₀` and `ε₀` are also units, so they can be named as a conversion target.
- A `_` marks the literal subscript. `dotted_constant_name` maps Mathcad's dotted
  spelling to it (`N.A` → `N_A`, `R.∞` → `R_∞`, `a.0` → `a_0`); `μ₀`, `ε₀` and
  `Φ₀` are accepted as well, with either micro/mu character.

## Affine temperature metadata

`lookup_unit_info` reports affine point metadata:

- `°C`, `degC`, and `℃`: dimension temperature, `affine == true`,
  `scale == Affine { scale: 1.0, offset: 273.15 }`, `factor == 1.0`.
- `°F`, `degF`, and `℉`: dimension temperature, `affine == true`,
  `scale == Affine { scale: 5/9, offset: 273.15 - 32*5/9 }`,
  `factor == 5/9`.
- `lookup_unit_info` on a prefixed affine unit returns `None`.
- Mathcad delta units (`Δ°C`, `Δ°F`, `Δ℃`, `Δ℉`) and the Rankine alias `R`
  are linear (`affine == false`); exact Mathcad customary factors follow the
  reference definitions (`slug = 14.5939029372064`, `lbf = g0 * lb`,
  `psi = lbf/in^2`, `psf = lbf/ft^2`, `hp = 550 ft*lbf/s`).
- **Important distinction:** `Quantity::from_unit`/`to_unit`/`convert` are
  linear/scale-only and use `factor`, not offsets. Affine point conversion
  (`20 °C`, `to_unit(32 °F, "°C")`, absolute-zero rejection) is a
  `mathcrab-core` contract in [`core-value-eval.md`](core-value-eval.md).
- `UnitScale::to_si`/`from_si` round-trip finite values for both linear and
  affine scales; verify `to_si(0)`/`from_si(0)` for Celsius/Fahrenheit.

## Required test coverage (TP-01)

Add `crates/mathcrab-units/tests/conformance.rs` covering:

1. Every `Dimension` constant/order, `Display` (monomials, dimensionless,
   negative/multiple exponents), `checked_mul/div/powi` success and overflow at
   both `i8::MAX` and `i8::MIN` boundaries; no panic.
2. All prefixes (including `da` longest-first and three micro spellings),
   exact-vs-prefix precedence, non-prefixable rejection, unknown/bare prefix
   rejection, case sensitivity, affine prefix rejection.
3. Catalogue presence and dimension identities for every category; numeric
   factors within relative tolerance 1e-12. Include mutually consistent
   identities (`N = kg·m/s²`, `J = N·m`, `W = J/s`, `Pa = N/m²`, `V = W/A`,
   `Ω = V/A`, `F = C/V`, `Wb = V·s`, `T = Wb/m²`, `H = Wb/A`, `L = 1e-3 m³`,
   `deg = π/180`, `degR = 5/9 K`).
4. `lookup_unit_info` metadata field consistency and `unit_symbols()` contains
   each canonical table symbol exactly once (no duplicate canonical entries).
5. `Quantity::from_unit`/`to_unit`/`convert`: round trips for length/mass/
   pressure/energy/angle, unknown unit and incompatible dimension errors with
   correct `expected`/`found`, scale-only behavior for affine symbols.
6. `UnitScale` linear/affine formulas and round trips; `is_affine`/
   `scale_factor`; finite extreme values/negative values.
7. Error `Display`/`Error` trait behavior for `UnitError`.
8. Determinism/idempotence: repeated lookups/conversions give identical
   results; no panics on arbitrary/Unicode/empty/malformed symbols.
