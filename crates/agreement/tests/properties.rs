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

/// Rectangular complete ratings: 2..=25 items, 2..=5 raters, up to 4 categories.
fn ratings_strategy() -> impl Strategy<Value = Vec<Vec<Category>>> {
    (2usize..=25, 2usize..=5).prop_flat_map(|(items, raters)| {
        proptest::collection::vec(proptest::collection::vec(0u16..4, raters), items)
    })
}

/// Metrics that accept more than two raters.
fn multi_rater_metrics(n_raters: usize) -> Vec<Metric> {
    METRICS
        .iter()
        .copied()
        .filter(|m| n_raters == 2 || !matches!(m, Metric::CohenKappa))
        .collect()
}

proptest! {
    /// Chance-corrected agreement lives in [-1, 1]; raw agreement in [0, 1]. A value outside
    /// those bounds means the chance term is wrong, which is the most likely way to get one
    /// of these formulas subtly incorrect.
    #[test]
    fn estimates_stay_in_bounds(rows in ratings_strategy()) {
        let n_raters = rows[0].len();
        let r = Ratings::complete(rows).unwrap();
        for m in multi_rater_metrics(n_raters) {
            let e = agreement(&r, m).unwrap();
            prop_assert!(e.point.is_finite(), "{m:?} produced {}", e.point);
            let lower = if matches!(m, Metric::PercentAgreement) { 0.0 } else { -1.0 };
            prop_assert!(
                e.point >= lower - 1e-9 && e.point <= 1.0 + 1e-9,
                "{m:?} = {} outside [{lower}, 1]", e.point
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
        for m in multi_rater_metrics(n_raters) {
            let e = agreement(&r, m).unwrap();
            prop_assert!((e.point - 1.0).abs() < 1e-9, "{m:?} = {}", e.point);
        }
    }

    /// These are *nominal* statistics: category labels carry no order or magnitude, so
    /// renaming them must not move any number. Catches accidental use of a label as a value.
    #[test]
    fn relabeling_categories_changes_nothing(rows in ratings_strategy(), shift in 1u16..4) {
        let n_raters = rows[0].len();
        let relabeled: Vec<Vec<Category>> = rows
            .iter()
            .map(|row| row.iter().map(|c| (c + shift) % 4).collect())
            .collect();

        let a = Ratings::complete(rows).unwrap();
        let b = Ratings::complete(relabeled).unwrap();

        for m in multi_rater_metrics(n_raters) {
            let x = agreement(&a, m).unwrap().point;
            let y = agreement(&b, m).unwrap().point;
            prop_assert!((x - y).abs() < 1e-9, "{m:?}: {x} vs {y} after relabel");
        }
    }

    /// Raters are exchangeable, so reversing the column order must not move any number.
    #[test]
    fn reversing_rater_order_changes_nothing(rows in ratings_strategy()) {
        let n_raters = rows[0].len();
        let reversed: Vec<Vec<Category>> = rows
            .iter()
            .map(|row| row.iter().rev().copied().collect())
            .collect();

        let a = Ratings::complete(rows).unwrap();
        let b = Ratings::complete(reversed).unwrap();

        for m in multi_rater_metrics(n_raters) {
            let x = agreement(&a, m).unwrap().point;
            let y = agreement(&b, m).unwrap().point;
            prop_assert!((x - y).abs() < 1e-9, "{m:?}: {x} vs {y} after reversal");
        }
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
        let cohen = agreement(&r, Metric::CohenKappa).unwrap().point;
        let fleiss = agreement(&r, Metric::FleissKappa).unwrap().point;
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
        let fleiss = agreement(&r, Metric::FleissKappa).unwrap().point;
        let ac1 = agreement(&r, Metric::GwetAc1).unwrap().point;
        prop_assert!(ac1 >= fleiss - 1e-9, "ac1 {ac1} below fleiss {fleiss}");
    }

    /// **Fleiss' kappa <= Cohen's kappa on two raters, always.** With pooled
    /// `p = (p_A + p_B)/2`, the difference in chance terms is
    /// `sum(p^2) - sum(p_A * p_B) = sum((p_A - p_B)^2)/4 >= 0`. Fleiss' chance term is never
    /// smaller, so its statistic is never larger, with equality exactly when the two raters
    /// share a marginal distribution — which is what the matched-marginals test above pins.
    #[test]
    fn fleiss_never_exceeds_cohen_on_two_raters(
        rows in (2usize..=25).prop_flat_map(|items| {
            proptest::collection::vec(proptest::collection::vec(0u16..4, 2), items)
        }),
    ) {
        let r = Ratings::complete(rows).unwrap();
        let cohen = agreement(&r, Metric::CohenKappa).unwrap().point;
        let fleiss = agreement(&r, Metric::FleissKappa).unwrap().point;
        prop_assert!(fleiss <= cohen + 1e-9, "fleiss {fleiss} exceeds cohen {cohen}");
    }
}
