//! Pure Calculation-tab error tracing navigation.
//!
//! Mathcad Prime exposes `Go to first error`, `Go to previous error`, `Go to
//! next error`, and `Go to last error` commands (`WorksheetCommands.cs`,
//! `CalculationErrorTracingRibbonBar.cs`). This module orders failing regions
//! by worksheet reading order and provides deterministic cursor navigation
//! without any GUI dependency.

/// Direction of an error-tracing jump.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorNavigation {
    /// Jump to the first error in reading order.
    First,
    /// Jump to the previous error (clamped at the first).
    Previous,
    /// Jump to the next error (clamped at the last).
    Next,
    /// Jump to the last error in reading order.
    Last,
}

impl ErrorNavigation {
    /// All four error-tracing commands in ribbon order.
    pub const ALL: &'static [Self] = &[Self::First, Self::Previous, Self::Next, Self::Last];

    /// Ribbon button label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::First => "First Error",
            Self::Previous => "Previous Error",
            Self::Next => "Next Error",
            Self::Last => "Last Error",
        }
    }
}

/// Pure cursor over failing region ids in reading order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ErrorTrace {
    errors: Vec<u64>,
    cursor: Option<usize>,
}

impl ErrorTrace {
    /// Construct an empty trace.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the failing region list, preserving the cursor when the
    /// current region is still failing.
    pub fn refresh(&mut self, errors: Vec<u64>) {
        let current = self.current();
        self.errors = errors;
        self.cursor =
            current.and_then(|id| self.errors.iter().position(|candidate| *candidate == id));
    }

    /// Failing region ids in reading order.
    pub fn errors(&self) -> &[u64] {
        &self.errors
    }

    /// Number of failing regions.
    pub fn len(&self) -> usize {
        self.errors.len()
    }

    /// True when no region currently fails.
    pub fn is_empty(&self) -> bool {
        self.errors.is_empty()
    }

    /// Currently focused failing region, if any.
    pub fn current(&self) -> Option<u64> {
        self.cursor
            .and_then(|index| self.errors.get(index).copied())
    }

    /// Navigate according to `navigation`, returning the newly focused region.
    pub fn navigate(&mut self, navigation: ErrorNavigation) -> Option<u64> {
        if self.errors.is_empty() {
            self.cursor = None;
            return None;
        }
        let last = self.errors.len() - 1;
        let next_index = match navigation {
            ErrorNavigation::First => 0,
            ErrorNavigation::Last => last,
            ErrorNavigation::Next => match self.cursor {
                None => 0,
                Some(index) => (index + 1).min(last),
            },
            ErrorNavigation::Previous => match self.cursor {
                None => last,
                Some(index) => index.saturating_sub(1),
            },
        };
        self.cursor = Some(next_index);
        self.errors.get(next_index).copied()
    }

    /// Jump directly to a failing region id if present.
    pub fn focus(&mut self, region_id: u64) -> bool {
        if let Some(index) = self.errors.iter().position(|id| *id == region_id) {
            self.cursor = Some(index);
            true
        } else {
            false
        }
    }
}

/// Navigate directly over a slice of failing region ids without state.
pub fn navigate_error(
    errors: &[u64],
    current: Option<u64>,
    navigation: ErrorNavigation,
) -> Option<u64> {
    let mut trace = ErrorTrace::new();
    trace.refresh(errors.to_vec());
    if let Some(current) = current {
        trace.focus(current);
    }
    trace.navigate(navigation)
}

/// Order failing region identifiers by `(page, y, x, id)` reading order.
pub fn order_failing_regions(
    regions: impl IntoIterator<Item = (u64, usize, f32, f32)>,
) -> Vec<u64> {
    let mut entries: Vec<(u64, usize, f32, f32)> = regions.into_iter().collect();
    entries.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then(a.2.total_cmp(&b.2))
            .then(a.3.total_cmp(&b.3))
            .then(a.0.cmp(&b.0))
    });
    let mut out = Vec::with_capacity(entries.len());
    for (id, _, _, _) in entries {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_clamps_and_handles_empty_trace() {
        let mut trace = ErrorTrace::new();
        assert_eq!(trace.navigate(ErrorNavigation::Next), None);
        assert_eq!(trace.navigate(ErrorNavigation::First), None);

        trace.refresh(vec![2, 5, 9]);
        assert_eq!(trace.navigate(ErrorNavigation::First), Some(2));
        assert_eq!(trace.navigate(ErrorNavigation::Next), Some(5));
        assert_eq!(trace.navigate(ErrorNavigation::Next), Some(9));
        assert_eq!(trace.navigate(ErrorNavigation::Next), Some(9));
        assert_eq!(trace.navigate(ErrorNavigation::Previous), Some(5));
        assert_eq!(trace.navigate(ErrorNavigation::Last), Some(9));
        assert_eq!(trace.navigate(ErrorNavigation::First), Some(2));
        assert_eq!(trace.navigate(ErrorNavigation::Previous), Some(2));
        assert_eq!(trace.current(), Some(2));
    }

    #[test]
    fn previous_from_unset_goes_to_last_and_next_goes_to_first() {
        assert_eq!(
            navigate_error(&[1, 3, 4], None, ErrorNavigation::Next),
            Some(1)
        );
        assert_eq!(
            navigate_error(&[1, 3, 4], None, ErrorNavigation::Previous),
            Some(4)
        );
        assert_eq!(
            navigate_error(&[1, 3, 4], Some(99), ErrorNavigation::Next),
            Some(1)
        );
    }

    #[test]
    fn refresh_preserves_current_region_when_still_failing() {
        let mut trace = ErrorTrace::new();
        trace.refresh(vec![1, 4, 8]);
        trace.navigate(ErrorNavigation::Next);
        trace.navigate(ErrorNavigation::Next);
        assert_eq!(trace.current(), Some(4));
        trace.refresh(vec![4, 8, 12]);
        assert_eq!(trace.current(), Some(4));
        trace.refresh(vec![8, 12]);
        assert_eq!(trace.current(), None);
    }

    #[test]
    fn orders_regions_by_page_then_geometry() {
        let ordered = order_failing_regions(vec![
            (9, 1, 10.0, 10.0),
            (3, 0, 50.0, 20.0),
            (1, 0, 10.0, 30.0),
            (2, 0, 10.0, 20.0),
        ]);
        assert_eq!(ordered, vec![2, 1, 3, 9]);
    }
}
