//! Pure, toolkit-free Functions browser model.
//!
//! Every entry and category is derived directly from
//! [`mathcrab_core::all_function_docs`]; there is no second function table.
//! The model provides live tokenized search, category grouping, signature
//! arity parsing, and Mathcad-style `name(▯, ▯)` insertion text used by both
//! the Functions Ribbon tab and the toggleable All Functions side panel.

use mathcrab_core::{FunctionCategory, FunctionDoc, all_function_docs};

/// Grouping used by the Functions Ribbon category dropdowns and the browser
/// filter. Each group aggregates one or more [`FunctionCategory`] values from
/// the core metadata registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FunctionBrowserGroup {
    /// Trigonometric functions.
    Trig,
    /// Hyperbolic functions.
    Hyperbolic,
    /// Special functions, Bessel/Airy, and complex-number helpers.
    SpecialBessel,
    /// Calculus operators and callable calculus builtins.
    Calculus,
    /// Matrix, vector, array, and lookup functions.
    MatrixVector,
    /// Descriptive statistics.
    Statistics,
    /// Outliers, missing values, ranks, extrema, and principal components.
    DataAnalysis,
    /// Probability distributions and sampling.
    Probability,
    /// Curve fitting, interpolation, regression, and smoothing.
    CurveFitting,
    /// Design matrices, screening of factors, and Monte Carlo simulation.
    DesignOfExperiments,
    /// Root finding and solve-block terminators.
    Solving,
    /// ODE/PDE differential-equation solvers.
    DifferentialEquations,
    /// Fourier transforms, signal windows, and spectral analysis.
    FourierSignal,
    /// Design and use of digital filters.
    DigitalFilters,
    /// Filters, edges, shapes, histograms and colors of images.
    ImageProcessing,
    /// Financial functions.
    Finance,
    /// String functions.
    String,
    /// Worksheet-relative file access and data import/export functions.
    FileAccess,
    /// Remaining arithmetic, rounding, logarithmic, exponential, piecewise,
    /// logical, type-predicate, and operator-alias functions.
    General,
}

impl FunctionBrowserGroup {
    /// All browser groups in Ribbon display order.
    pub const ALL: &'static [Self] = &[
        Self::Trig,
        Self::Hyperbolic,
        Self::SpecialBessel,
        Self::Calculus,
        Self::MatrixVector,
        Self::Statistics,
        Self::DataAnalysis,
        Self::Probability,
        Self::CurveFitting,
        Self::DesignOfExperiments,
        Self::Solving,
        Self::DifferentialEquations,
        Self::FourierSignal,
        Self::DigitalFilters,
        Self::ImageProcessing,
        Self::Finance,
        Self::String,
        Self::FileAccess,
        Self::General,
    ];

    /// Human-readable dropdown label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Trig => "Trigonometry",
            Self::Hyperbolic => "Hyperbolic",
            Self::SpecialBessel => "Special and Bessel",
            Self::Calculus => "Calculus",
            Self::MatrixVector => "Matrix and vector",
            Self::Statistics => "Statistics",
            Self::DataAnalysis => "Data analysis",
            Self::Probability => "Probability",
            Self::CurveFitting => "Curve fitting",
            Self::DesignOfExperiments => "Design of experiments",
            Self::Solving => "Solving",
            Self::DifferentialEquations => "Differential equations",
            Self::FourierSignal => "Fourier and signal",
            Self::DigitalFilters => "Digital filters",
            Self::ImageProcessing => "Image processing",
            Self::Finance => "Finance",
            Self::String => "Text",
            Self::FileAccess => "File access",
            Self::General => "General",
        }
    }

    /// Core metadata categories owned by this browser group.
    pub const fn categories(self) -> &'static [FunctionCategory] {
        match self {
            Self::Trig => &[FunctionCategory::Trig],
            Self::Hyperbolic => &[FunctionCategory::Hyperbolic],
            Self::SpecialBessel => &[
                FunctionCategory::Special,
                FunctionCategory::Bessel,
                FunctionCategory::Complex,
            ],
            Self::Calculus => &[FunctionCategory::Calculus],
            Self::MatrixVector => &[
                FunctionCategory::Matrix,
                FunctionCategory::Vector,
                FunctionCategory::Array,
                FunctionCategory::Lookup,
            ],
            Self::Statistics => &[FunctionCategory::Statistics],
            Self::DataAnalysis => &[FunctionCategory::DataAnalysis],
            Self::Probability => &[FunctionCategory::Probability],
            Self::CurveFitting => &[FunctionCategory::Fitting],
            Self::DesignOfExperiments => &[FunctionCategory::DesignOfExperiments],
            Self::Solving => &[FunctionCategory::Solving],
            Self::DifferentialEquations => &[FunctionCategory::DifferentialEquations],
            Self::FourierSignal => &[FunctionCategory::Signal],
            Self::DigitalFilters => &[FunctionCategory::Filters],
            Self::ImageProcessing => &[FunctionCategory::ImageProcessing],
            Self::Finance => &[FunctionCategory::Finance],
            Self::String => &[FunctionCategory::String],
            Self::FileAccess => &[FunctionCategory::FileAccess],
            Self::General => &[
                FunctionCategory::Rounding,
                FunctionCategory::Logarithm,
                FunctionCategory::Exponential,
                FunctionCategory::Piecewise,
                FunctionCategory::Logic,
                FunctionCategory::Arithmetic,
                FunctionCategory::Type,
                FunctionCategory::Operator,
            ],
        }
    }

    /// Group that owns a core metadata category.
    pub fn from_category(category: FunctionCategory) -> Self {
        for &group in Self::ALL {
            if group.categories().contains(&category) {
                return group;
            }
        }
        Self::General
    }

    /// Whether `category` belongs to this group.
    pub fn contains_category(self, category: FunctionCategory) -> bool {
        self.categories().contains(&category)
    }

    /// Metadata entries in this group, in registry order.
    pub fn docs(self) -> impl Iterator<Item = &'static FunctionDoc> {
        all_function_docs()
            .iter()
            .filter(move |doc| self.contains_category(doc.category))
    }
}

/// Toggleable All Functions side panel state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FunctionBrowser {
    open: bool,
    query: String,
    group: Option<FunctionBrowserGroup>,
}

impl FunctionBrowser {
    /// Create a closed browser with an empty query and no category filter.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the side panel is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open the side panel.
    pub fn open(&mut self) {
        self.open = true;
    }

    /// Close the side panel.
    pub fn close(&mut self) {
        self.open = false;
    }

    /// Toggle the side panel.
    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    /// Current live search query.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Replace the live search query.
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
    }

    /// Current optional category filter.
    pub fn group(&self) -> Option<FunctionBrowserGroup> {
        self.group
    }

    /// Set or clear the category filter.
    pub fn set_group(&mut self, group: Option<FunctionBrowserGroup>) {
        self.group = group;
    }

    /// Filtered function entries for the current query and category.
    pub fn results(&self) -> Vec<&'static FunctionDoc> {
        search_functions(&self.query, self.group)
    }

    /// Function inserted when the user confirms the search with `Enter`: an
    /// exact name, else a name starting with the query, else the first result.
    pub fn best_match(&self) -> Option<&'static FunctionDoc> {
        let query = self.query.trim().to_lowercase();
        let results = self.results();
        let named = |matches: &dyn Fn(&str) -> bool| {
            results
                .iter()
                .copied()
                .find(|doc| matches(&doc.name.to_lowercase()))
        };
        named(&|name| name == query)
            .or_else(|| named(&|name| name.starts_with(&query)))
            .or_else(|| results.first().copied())
    }
}

/// Search the core function metadata registry.
///
/// The query is split on ASCII whitespace; every term must appear
/// (case-insensitively) in the function name, signature, summary, or category
/// label. Results preserve registry order and are optionally restricted to one
/// browser group. Alternative spellings of operators are left out.
pub fn search_functions(
    query: &str,
    group: Option<FunctionBrowserGroup>,
) -> Vec<&'static FunctionDoc> {
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|term| term.to_lowercase())
        .collect();
    all_function_docs()
        .iter()
        .filter(|doc| !doc.is_operator_alias())
        .filter(|doc| group.is_none_or(|group| group.contains_category(doc.category)))
        .filter(|doc| {
            if terms.is_empty() {
                return true;
            }
            let haystack = format!(
                "{} {} {} {}",
                doc.name,
                doc.signature,
                doc.summary,
                doc.category.as_str()
            )
            .to_lowercase();
            terms.iter().all(|term| haystack.contains(term))
        })
        .collect()
}

/// Parse the parameter count from a registered signature such as
/// `atan2(x, y)` or `round(x, [n])`.
///
/// Optional parameters in brackets still occupy an insert placeholder, matching
/// Mathcad's function insertion template `name(▯, ▯)`.
pub fn signature_arity(signature: &str) -> usize {
    let Some(open) = signature.find('(') else {
        return 0;
    };
    let Some(close) = signature.rfind(')') else {
        return 0;
    };
    if close <= open {
        return 0;
    }
    let inner = &signature[open + 1..close];
    if inner.trim().is_empty() {
        return 0;
    }
    let mut depth = 0usize;
    let mut count = 1usize;
    let mut has_content = false;
    for ch in inner.chars() {
        match ch {
            '[' | '(' => {
                depth += 1;
                has_content = true;
            }
            ']' | ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => count += 1,
            ch if !ch.is_whitespace() => has_content = true,
            _ => {}
        }
    }
    if has_content { count } else { 0 }
}

/// Insertion template for a function entry: `name(▯, ▯)` with one placeholder
/// per signature parameter.
pub fn insertion_text(doc: &FunctionDoc) -> String {
    let arity = signature_arity(doc.signature);
    if arity == 0 {
        return format!("{}()", doc.name);
    }
    let placeholders = std::iter::repeat_n("▯", arity)
        .collect::<Vec<_>>()
        .join(", ");
    format!("{}({placeholders})", doc.name)
}

/// Function name and argument count for structured math-region insertion.
pub fn insertion_template(doc: &FunctionDoc) -> (&'static str, usize) {
    (doc.name, signature_arity(doc.signature))
}

/// Browser category for a core category label, if recognizable.
pub fn group_for_category_label(label: &str) -> Option<FunctionBrowserGroup> {
    FunctionBrowserGroup::ALL
        .iter()
        .copied()
        .find(|group| group.label().eq_ignore_ascii_case(label))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mathcrab_core::FunctionCategory;

    #[test]
    fn every_registry_function_is_owned_by_exactly_one_group() {
        for &category in FunctionCategory::ALL {
            let owners: Vec<FunctionBrowserGroup> = FunctionBrowserGroup::ALL
                .iter()
                .copied()
                .filter(|group| group.contains_category(category))
                .collect();
            assert_eq!(
                owners.len(),
                1,
                "category {:?} must belong to exactly one browser group",
                category
            );
            assert_eq!(FunctionBrowserGroup::from_category(category), owners[0]);
        }
        let total: usize = FunctionBrowserGroup::ALL
            .iter()
            .map(|group| group.docs().count())
            .sum();
        assert_eq!(total, all_function_docs().len());
    }

    #[test]
    fn required_category_labels_are_present() {
        let labels: Vec<&str> = FunctionBrowserGroup::ALL
            .iter()
            .map(|group| group.label())
            .collect();
        for required in [
            "Trigonometry",
            "Hyperbolic",
            "Special and Bessel",
            "Calculus",
            "Matrix and vector",
            "Statistics",
            "Data analysis",
            "Probability",
            "Curve fitting",
            "Solving",
            "Differential equations",
            "Fourier and signal",
            "Finance",
            "Text",
            "File access",
        ] {
            assert!(labels.contains(&required), "missing category {required}");
        }
    }

    #[test]
    fn search_matches_name_signature_summary_and_category() {
        assert!(
            search_functions("bessel", Some(FunctionBrowserGroup::SpecialBessel))
                .iter()
                .any(|doc| doc.name == "J0")
        );
        assert!(
            search_functions("READCSV", None)
                .iter()
                .any(|doc| doc.name == "READCSV")
        );
        assert!(
            search_functions("csv write", None)
                .iter()
                .any(|doc| doc.name == "WRITECSV")
        );
        assert!(
            search_functions("normal cdf", Some(FunctionBrowserGroup::Probability))
                .iter()
                .any(|doc| doc.name == "pnorm")
        );
        assert!(search_functions("not-a-real-function", None).is_empty());
    }

    #[test]
    fn category_filter_scopes_results() {
        let trig = search_functions("", Some(FunctionBrowserGroup::Trig));
        assert!(
            trig.iter()
                .all(|doc| doc.category == FunctionCategory::Trig)
        );
        assert!(trig.iter().any(|doc| doc.name == "sin"));
        let file = search_functions("", Some(FunctionBrowserGroup::FileAccess));
        assert!(file.iter().any(|doc| doc.name == "READCSV"));
        assert!(
            file.iter()
                .all(|doc| doc.category == FunctionCategory::FileAccess)
        );
    }

    #[test]
    fn insert_text_builds_mathcad_placeholders_from_signature_arity() {
        assert_eq!(signature_arity("sin(z)"), 1);
        assert_eq!(signature_arity("atan2(x, y)"), 2);
        assert_eq!(signature_arity("round(x, [n])"), 2);
        assert_eq!(signature_arity("fv(rate, nper, pmt, [pv], [type])"), 5);
        let sin = mathcrab_core::function_doc("sin").unwrap();
        assert_eq!(insertion_text(sin), "sin(▯)");
        assert_eq!(insertion_template(sin), ("sin", 1));
        let atan2 = mathcrab_core::function_doc("atan2").unwrap();
        assert_eq!(insertion_text(atan2), "atan2(▯, ▯)");
        let readcsv = mathcrab_core::function_doc("READCSV").unwrap();
        assert_eq!(insertion_text(readcsv), "READCSV(▯, ▯, ▯)");
    }

    #[test]
    fn browser_state_toggles_and_filters_live() {
        let mut browser = FunctionBrowser::new();
        assert!(!browser.is_open());
        browser.toggle();
        assert!(browser.is_open());
        browser.set_query("matrix inverse");
        assert!(
            browser
                .results()
                .iter()
                .any(|doc| doc.name == "inverse" || doc.name == "matrix_inverse")
        );
        browser.set_group(Some(FunctionBrowserGroup::Statistics));
        assert!(browser.results().is_empty());
        browser.set_query("mean");
        assert!(browser.results().iter().any(|doc| doc.name == "mean"));
        browser.set_group(None);
        browser.close();
        assert!(!browser.is_open());
    }
}
