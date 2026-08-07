//! Nominal-scale agreement statistics.

use crate::{Category, Error, Ratings};
use std::collections::BTreeMap;

/// How many raters chose each category on one item. Missing ratings are dropped.
type ItemCounts = BTreeMap<Category, usize>;

fn item_counts(row: &[Option<Category>]) -> ItemCounts {
    let mut counts = ItemCounts::new();
    for cat in row.iter().flatten() {
        *counts.entry(*cat).or_default() += 1;
    }
    counts
}

/// Ratings present on one item. Deliberately not required to be constant across items.
fn n_ratings(counts: &ItemCounts) -> usize {
    counts.values().sum()
}

/// Fraction of the `n * (n - 1)` ordered rater pairs on one item that concur.
///
/// The single definition of "observed agreement on an item" in the crate: percent agreement and
/// AC1 both mean this by it, and both reach it through [`CountMatrix::observed`].
fn pair_agreement(counts: &ItemCounts) -> f64 {
    let n = n_ratings(counts) as f64;
    let sum_sq: f64 = counts.values().map(|&c| (c * c) as f64).sum();
    (sum_sq - n) / (n * (n - 1.0))
}

/// Per-item category counts. Percent agreement and Gwet's AC1 are computed from this.
struct CountMatrix {
    /// `items[i][category] = how many raters chose it`. Only present categories are keyed, and
    /// only pairable items (two ratings or more) are retained.
    items: Vec<ItemCounts>,
}

impl CountMatrix {
    /// Build from ratings, keeping only items carrying at least two ratings.
    ///
    /// The number of ratings per item is deliberately **not** required to be constant: real
    /// annotation has partial overlap, so one item may be rated by two people and the next by
    /// three. Statistics that genuinely need a constant count ask for it explicitly.
    fn build(r: &Ratings) -> Result<Self, Error> {
        // Items below two ratings are unpairable: one rating says nothing about agreement.
        let items: Vec<ItemCounts> = r
            .rows()
            .map(item_counts)
            .filter(|counts| n_ratings(counts) >= 2)
            .collect();

        if items.is_empty() {
            return Err(Error::TooFew);
        }
        Ok(Self { items })
    }

    /// Mean observed agreement: for each item, the fraction of rater *pairs* that concur.
    fn observed(&self) -> f64 {
        let per_item: f64 = self.items.iter().map(pair_agreement).sum();
        per_item / self.items.len() as f64
    }

    /// Mean over items of each category's within-item share, in category order. AC1's chance
    /// model, and the form that stays well defined when items carry different numbers of
    /// ratings. Identical to the pooled proportions when the count is constant.
    fn mean_shares(&self) -> Vec<f64> {
        let mut acc: BTreeMap<Category, f64> = BTreeMap::new();
        for counts in &self.items {
            let n = n_ratings(counts) as f64;
            for (&cat, &c) in counts {
                *acc.entry(cat).or_default() += c as f64 / n;
            }
        }
        let items = self.items.len() as f64;
        acc.into_values().map(|v| v / items).collect()
    }
}

/// Shared final step. Cohen and AC1 are both `(observed - chance) / (1 - chance)`; only the
/// chance model differs.
fn chance_corrected(observed: f64, chance: f64) -> f64 {
    if (1.0 - chance).abs() < f64::EPSILON {
        // Chance agreement is total (one category used throughout), so the statistic is
        // undefined. Report perfect agreement rather than NaN.
        return if (observed - 1.0).abs() < f64::EPSILON {
            1.0
        } else {
            0.0
        };
    }
    (observed - chance) / (1.0 - chance)
}

/// Gwet's AC1. Same observed agreement as Fleiss; a chance model that does not collapse when
/// the marginals are skewed.
///
/// Chance term is `(1/(q-1)) * sum(p_j * (1 - p_j))` over `q` categories. Because it does not
/// square the proportions, a category holding 95% of assignments no longer drives expected
/// agreement to ~0.95 — which is the whole reason this statistic is in the set.
pub fn gwet_ac1(r: &Ratings) -> Result<f64, Error> {
    let m = CountMatrix::build(r)?;
    let p = m.mean_shares();
    let q = p.len();
    if q < 2 {
        // A single observed category: everyone agreed, and there is nothing to correct for.
        return Ok(1.0);
    }
    let spread: f64 = p.iter().map(|v| v * (1.0 - v)).sum();
    let chance = spread / (q - 1) as f64;
    Ok(chance_corrected(m.observed(), chance))
}

/// Mean pairwise observed agreement across raters, averaged over items.
///
/// Generalises to any number of raters: for each item, the fraction of rater *pairs* that
/// agree. Items with fewer than two present ratings contribute nothing — with none left, there
/// is nothing to average and the result is [`Error::TooFew`].
pub fn percent_agreement(r: &Ratings) -> Result<f64, Error> {
    Ok(CountMatrix::build(r)?.observed())
}

/// Cohen's kappa: `(po - pe) / (1 - pe)`.
///
/// Exactly two raters, nominal. Expected agreement comes from the observed marginals, which is
/// precisely why it collapses on skewed data — see `Metric::GwetAc1`.
pub fn cohen_kappa(r: &Ratings) -> Result<f64, Error> {
    if r.n_raters() != 2 {
        return Err(Error::NeedsExactlyTwoRaters);
    }

    let mut n = 0.0;
    let mut observed = 0.0;
    // Ordered maps, so the marginal sum below adds its terms in a fixed order and the
    // statistic is bit-for-bit reproducible across runs.
    let mut marg_a: BTreeMap<Category, f64> = BTreeMap::new();
    let mut marg_b: BTreeMap<Category, f64> = BTreeMap::new();

    for row in r.rows() {
        let (Some(a), Some(b)) = (row[0], row[1]) else {
            continue; // pairwise deletion
        };
        n += 1.0;
        if a == b {
            observed += 1.0;
        }
        *marg_a.entry(a).or_default() += 1.0;
        *marg_b.entry(b).or_default() += 1.0;
    }

    if n == 0.0 {
        return Err(Error::TooFew);
    }

    let po = observed / n;
    let pe: f64 = marg_a
        .iter()
        .map(|(cat, count)| (count / n) * (marg_b.get(cat).copied().unwrap_or(0.0) / n))
        .sum();

    Ok(chance_corrected(po, pe))
}

/// Krippendorff's alpha, nominal difference function.
///
/// **The statistic for variable rater counts.** Unlike Fleiss' kappa it does not require every
/// item to carry the same number of ratings, which is what real annotation looks like once
/// overlap is partial: one ticket reviewed by two people, the next by three, some by one.
/// Items with a single rating are excluded — one rating says nothing about agreement.
///
/// Built from a coincidence matrix: every ordered pair of ratings within an item contributes
/// `1 / (m - 1)`, where `m` is that item's rating count. That weighting is what makes items of
/// differing size comparable.
///
/// `alpha = 1 - D_observed / D_expected`. Expected disagreement divides by `n - 1` rather than
/// `n`, a small-sample correction which is why alpha sits slightly above Fleiss' kappa on the
/// same data and converges to it as the sample grows.
pub fn krippendorff_alpha(r: &Ratings) -> Result<f64, Error> {
    // Coincidence matrix, keyed by ordered category pair. An item with a single rating
    // contributes no pairs, and so drops out on its own.
    let mut coincidence: BTreeMap<(Category, Category), f64> = BTreeMap::new();

    for row in r.rows() {
        let present: Vec<Category> = row.iter().flatten().copied().collect();
        let m = present.len();
        if m < 2 {
            continue;
        }
        let weight = 1.0 / (m - 1) as f64;
        for (i, &a) in present.iter().enumerate() {
            // Every *other* position on this item pairs with `a`.
            for &b in present[..i].iter().chain(&present[i + 1..]) {
                *coincidence.entry((a, b)).or_default() += weight;
            }
        }
    }

    if coincidence.is_empty() {
        return Err(Error::TooFew);
    }

    // Row sums, and the grand total.
    let mut marginal: BTreeMap<Category, f64> = BTreeMap::new();
    for (&(a, _), &v) in &coincidence {
        *marginal.entry(a).or_default() += v;
    }
    let n: f64 = marginal.values().sum();
    if n <= 1.0 {
        return Err(Error::TooFew);
    }

    // Both disagreement terms are an off-diagonal sum: observed reads the coincidence cells,
    // expected reads the outer product of the marginals under independence.
    let observed_disagreement: f64 = coincidence
        .iter()
        .filter(|((a, b), _)| a != b)
        .map(|(_, &v)| v)
        .sum();

    let mut expected_disagreement = 0.0;
    for (a, &na) in &marginal {
        for (b, &nb) in &marginal {
            if a != b {
                expected_disagreement += na * nb;
            }
        }
    }
    let expected_disagreement = expected_disagreement / (n - 1.0);

    if expected_disagreement == 0.0 {
        // Everyone chose the same category throughout: no disagreement was possible.
        return Ok(1.0);
    }
    Ok(1.0 - observed_disagreement / expected_disagreement)
}
