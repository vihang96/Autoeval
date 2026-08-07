//! Property-based invariants.
//!
//! These catch a different class of error than the hand-derived fixtures do. A fixture proves
//! one input maps to one known output; a property proves a *relationship* holds across
//! thousands of inputs. A transposed index or a swapped numerator usually breaks a property
//! long before it breaks any particular example.

use autoeval_agreement::{Category, Metric, Ratings, agreement};
use proptest::prelude::*;

const METRICS: [Metric; 4] = [
    Metric::PercentAgreement,
    Metric::CohenKappa,
    Metric::KrippendorffAlpha,
    Metric::GwetAc1,
];

/// Rectangular complete ratings: 2..=25 items, `raters` raters, up to 4 categories.
fn ratings_of(raters: impl Strategy<Value = usize>) -> impl Strategy<Value = Vec<Vec<Category>>> {
    (2usize..=25, raters).prop_flat_map(|(items, raters)| {
        proptest::collection::vec(proptest::collection::vec(0u16..4, raters), items)
    })
}

fn ratings_strategy() -> impl Strategy<Value = Vec<Vec<Category>>> {
    ratings_of(2usize..=5)
}

/// The metrics defined at this rater count: Cohen's kappa is two-rater only.
fn applicable_metrics(n_raters: usize) -> impl Iterator<Item = Metric> {
    METRICS
        .into_iter()
        .filter(move |m| n_raters == 2 || !matches!(m, Metric::CohenKappa))
}

/// The point estimate alone. Every strategy here produces well-formed input, so the error
/// cases of `agreement` are unreachable and worth unwrapping rather than threading through.
fn point(ratings: &Ratings, metric: Metric) -> f64 {
    agreement(ratings, metric).unwrap().point
}

/// Assert that rewriting each row leaves every applicable metric exactly where it was.
fn assert_unmoved_by(
    rows: Vec<Vec<Category>>,
    what: &str,
    rewrite: impl Fn(&[Category]) -> Vec<Category>,
) -> Result<(), TestCaseError> {
    let n_raters = rows[0].len();
    let rewritten: Vec<Vec<Category>> = rows.iter().map(|row| rewrite(row)).collect();

    let before = Ratings::complete(rows).unwrap();
    let after = Ratings::complete(rewritten).unwrap();

    for m in applicable_metrics(n_raters) {
        let (x, y) = (point(&before, m), point(&after, m));
        prop_assert!((x - y).abs() < 1e-9, "{m:?}: {x} vs {y} after {what}");
    }
    Ok(())
}

proptest! {
    /// Chance-corrected agreement lives in [-1, 1]; raw agreement in [0, 1]. A value outside
    /// those bounds means the chance term is wrong, which is the most likely way to get one
    /// of these formulas subtly incorrect.
    #[test]
    fn estimates_stay_in_bounds(rows in ratings_strategy()) {
        let n_raters = rows[0].len();
        let r = Ratings::complete(rows).unwrap();
        for m in applicable_metrics(n_raters) {
            let p = point(&r, m);
            prop_assert!(p.is_finite(), "{m:?} produced {p}");
            let lower = if matches!(m, Metric::PercentAgreement) { 0.0 } else { -1.0 };
            prop_assert!(
                p >= lower - 1e-9 && p <= 1.0 + 1e-9,
                "{m:?} = {p} outside [{lower}, 1]"
            );
        }
    }

    /// Unanimity is agreement 1.0 for every metric, whatever the category distribution.
    #[test]
    fn unanimous_ratings_score_one(
        cats in proptest::collection::vec(0u16..4, 2..25),
        n_raters in 2usize..=5,
    ) {
        let rows: Vec<Vec<Category>> = cats.iter().map(|&c| vec![c; n_raters]).collect();
        let r = Ratings::complete(rows).unwrap();
        for m in applicable_metrics(n_raters) {
            let p = point(&r, m);
            prop_assert!((p - 1.0).abs() < 1e-9, "{m:?} = {p}");
        }
    }

    /// These are *nominal* statistics: category labels carry no order or magnitude, so
    /// renaming them must not move any number. Catches accidental use of a label as a value.
    #[test]
    fn relabeling_categories_changes_nothing(rows in ratings_strategy(), shift in 1u16..4) {
        assert_unmoved_by(rows, "relabel", |row| {
            row.iter().map(|c| (c + shift) % 4).collect()
        })?;
    }

    /// Raters are exchangeable, so reversing the column order must not move any number.
    #[test]
    fn reversing_rater_order_changes_nothing(rows in ratings_strategy()) {
        assert_unmoved_by(rows, "reversal", |row| row.iter().rev().copied().collect())?;
    }



}
