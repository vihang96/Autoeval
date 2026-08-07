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
    Metric::FleissKappa,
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

    /// Fleiss' kappa generalises Scott's pi, so it coincides with Cohen's kappa exactly when
    /// the two raters share a marginal distribution. Forcing that condition — by making rater
    /// B a permutation of rater A's ratings — pins two independently written implementations
    /// against each other.
    #[test]
    fn fleiss_equals_cohen_under_matched_marginals(
        cats in proptest::collection::vec(0u16..4, 4..30),
    ) {
        // Rater B sees the same multiset of labels, rotated by one item. Identical marginals
        // by construction; the pairings differ.
        let mut b = cats.clone();
        b.rotate_left(1);
        let rows: Vec<Vec<Category>> =
            cats.iter().zip(&b).map(|(&x, &y)| vec![x, y]).collect();

        let r = Ratings::complete(rows).unwrap();
        let cohen = point(&r, Metric::CohenKappa);
        let fleiss = point(&r, Metric::FleissKappa);
        prop_assert!((cohen - fleiss).abs() < 1e-9, "cohen {cohen} vs fleiss {fleiss}");
    }

    /// **AC1 >= Fleiss' kappa, always.** Both use pooled marginals `p`, so they differ only
    /// in the chance term: Fleiss uses `S = sum(p^2)`, AC1 uses `(1 - S)/(q - 1)`. By
    /// Cauchy-Schwarz `S >= 1/q`, which rearranges to `(1 - S)/(q - 1) <= S` — AC1's chance
    /// term is never larger, so its statistic is never smaller. Equality holds exactly when
    /// the categories are uniformly distributed.
    ///
    /// This is the formal content of the design's claim that AC1 "survives" the prevalence
    /// paradox: the more skewed the marginals, the wider the gap.
    ///
    /// Note the comparison is against *Fleiss*, not Cohen. `AC1 >= Cohen` is **not** a
    /// theorem — Cohen uses per-rater marginals and is violated readily on balanced data.
    #[test]
    fn ac1_is_never_below_fleiss(rows in ratings_strategy()) {
        let r = Ratings::complete(rows).unwrap();
        let fleiss = point(&r, Metric::FleissKappa);
        let ac1 = point(&r, Metric::GwetAc1);
        prop_assert!(ac1 >= fleiss - 1e-9, "ac1 {ac1} below fleiss {fleiss}");
    }

    /// **Fleiss' kappa <= Cohen's kappa on two raters, always.** With pooled
    /// `p = (p_A + p_B)/2`, the difference in chance terms is
    /// `sum(p^2) - sum(p_A * p_B) = sum((p_A - p_B)^2)/4 >= 0`. Fleiss' chance term is never
    /// smaller, so its statistic is never larger, with equality exactly when the two raters
    /// share a marginal distribution — which is what the matched-marginals test above pins.
    #[test]
    fn fleiss_never_exceeds_cohen_on_two_raters(rows in ratings_of(Just(2))) {
        let r = Ratings::complete(rows).unwrap();
        let cohen = point(&r, Metric::CohenKappa);
        let fleiss = point(&r, Metric::FleissKappa);
        prop_assert!(fleiss <= cohen + 1e-9, "fleiss {fleiss} exceeds cohen {cohen}");
    }
}
