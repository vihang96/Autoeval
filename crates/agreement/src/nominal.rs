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

/// Fraction of the `n * (n - 1)` ordered rater pairs on one item that concur.
///
/// The single definition of "observed agreement on an item" in the crate: percent agreement,
/// Fleiss and AC1 all mean this by it, and all three read it from here.
fn pair_agreement(counts: &ItemCounts, n_ratings: usize) -> f64 {
    let n = n_ratings as f64;
    let sum_sq: f64 = counts.values().map(|&c| (c * c) as f64).sum();
    (sum_sq - n) / (n * (n - 1.0))
}

/// Per-item category counts, plus the pooled category proportions.
///
/// Fleiss' kappa and Gwet's AC1 are both computed from this and differ **only** in their
/// chance term, so they share the derivation — which is what makes each one checkable by
/// inspection rather than by trust.
struct CountMatrix {
    /// `counts[item][category] = how many raters chose it`. Only present categories are keyed.
    counts: Vec<ItemCounts>,
    /// Ratings on each item. **Not** required to be constant — see `require_constant`.
    n_per_item: Vec<usize>,
}

impl CountMatrix {
    /// Build from ratings, keeping only items carrying at least two ratings.
    ///
    /// The number of ratings per item is deliberately **not** required to be constant: real
    /// annotation has partial overlap, so one item may be rated by two people and the next by
    /// three. Statistics that genuinely need a constant count ask for it explicitly.
    fn build(r: &Ratings) -> Result<Self, Error> {
        let mut counts = Vec::with_capacity(r.n_items());
        let mut n_per_item = Vec::with_capacity(r.n_items());

        for row in r.rows() {
            let row_counts = item_counts(row);
            let present: usize = row_counts.values().sum();
            if present < 2 {
                continue; // unpairable: one rating says nothing about agreement
            }
            counts.push(row_counts);
            n_per_item.push(present);
        }

        if counts.is_empty() {
            return Err(Error::TooFew);
        }
        Ok(Self { counts, n_per_item })
    }

    /// Ratings per item, if every item carries the same number. Fleiss' kappa is only defined
    /// under that condition.
    fn require_constant(&self) -> Result<usize, Error> {
        let first = self.n_per_item[0];
        if self.n_per_item.iter().all(|&n| n == first) {
            Ok(first)
        } else {
            Err(Error::RaggedRatingCounts)
        }
    }

    /// Mean observed agreement: for each item, the fraction of rater *pairs* that concur.
    fn observed(&self) -> f64 {
        let per_item: f64 = std::iter::zip(&self.counts, &self.n_per_item)
            .map(|(row, &n)| pair_agreement(row, n))
            .sum();
        per_item / self.counts.len() as f64
    }

    /// Proportion of *all assignments* landing in each category. Fleiss' chance model.
    fn pooled_p(&self) -> BTreeMap<Category, f64> {
        let mut totals: BTreeMap<Category, usize> = BTreeMap::new();
        for (&cat, &c) in self.counts.iter().flatten() {
            *totals.entry(cat).or_default() += c;
        }
        let denom: usize = self.n_per_item.iter().sum();
        totals
            .into_iter()
            .map(|(cat, t)| (cat, t as f64 / denom as f64))
            .collect()
    }

    /// Mean over items of each category's within-item share. AC1's chance model, and the form
    /// that stays well defined when items carry different numbers of ratings. Identical to
    /// `pooled_p` when the count is constant.
    fn mean_p(&self) -> BTreeMap<Category, f64> {
        let mut acc: BTreeMap<Category, f64> = BTreeMap::new();
        for (row, &n) in std::iter::zip(&self.counts, &self.n_per_item) {
            for (&cat, &c) in row {
                *acc.entry(cat).or_default() += c as f64 / n as f64;
            }
        }
        let items = self.counts.len() as f64;
        acc.into_iter().map(|(cat, v)| (cat, v / items)).collect()
    }
}

/// Shared final step. Cohen, Fleiss and AC1 are all `(observed - chance) / (1 - chance)`; only
/// the chance model differs.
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

/// Fleiss' kappa. Any number of raters, constant ratings per item, complete data.
///
/// Chance term is `sum(p_j^2)` over pooled category proportions.
///
/// ⚠️ **Fleiss' kappa generalises Scott's pi, not Cohen's kappa.** Fleiss pools the marginals
/// across raters; Cohen uses each rater's own. On two raters the two agree *only* when both
/// raters have identical marginal distributions — otherwise they legitimately differ (see the
/// tests). Do not treat a mismatch as a bug.
pub fn fleiss_kappa(r: &Ratings) -> Result<f64, Error> {
    let m = CountMatrix::build(r)?;
    m.require_constant()?;
    let chance: f64 = m.pooled_p().values().map(|p| p * p).sum();
    Ok(chance_corrected(m.observed(), chance))
}

/// Gwet's AC1. Same observed agreement as Fleiss; a chance model that does not collapse when
/// the marginals are skewed.
///
/// Chance term is `(1/(q-1)) * sum(p_j * (1 - p_j))` over `q` categories. Because it does not
/// square the proportions, a category holding 95% of assignments no longer drives expected
/// agreement to ~0.95 — which is the whole reason this statistic is in the set.
pub fn gwet_ac1(r: &Ratings) -> Result<f64, Error> {
    let m = CountMatrix::build(r)?;
    let p = m.mean_p();
    let q = p.len();
    if q < 2 {
        // A single observed category: everyone agreed, and there is nothing to correct for.
        return Ok(1.0);
    }
    let spread: f64 = p.values().map(|v| v * (1.0 - v)).sum();
    let chance = spread / (q - 1) as f64;
    Ok(chance_corrected(m.observed(), chance))
}

/// Mean pairwise observed agreement across raters, averaged over items.
///
/// Generalises to any number of raters: for each item, the fraction of rater *pairs* that
/// agree. Items with fewer than two present ratings contribute nothing.
pub fn percent_agreement(r: &Ratings) -> Result<f64, Error> {
    if r.n_raters() < 2 || r.n_items() == 0 {
        return Err(Error::TooFew);
    }

    let mut total = 0.0;
    let mut counted = 0usize;

    for row in r.rows() {
        let counts = item_counts(row);
        let present: usize = counts.values().sum();
        if present < 2 {
            continue;
        }
        total += pair_agreement(&counts, present);
        counted += 1;
    }

    if counted == 0 {
        return Err(Error::TooFew);
    }
    Ok(total / counted as f64)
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
/// same data and converges to it as the sample grows (see the tests).
pub fn krippendorff_alpha(r: &Ratings) -> Result<f64, Error> {
    // Coincidence matrix, keyed by ordered category pair.
    let mut coincidence: BTreeMap<(Category, Category), f64> = BTreeMap::new();
    let mut pairable = 0usize;

    for row in r.rows() {
        let present: Vec<Category> = row.iter().flatten().copied().collect();
        let m = present.len();
        if m < 2 {
            continue;
        }
        pairable += 1;
        let weight = 1.0 / (m - 1) as f64;
        for (i, &a) in present.iter().enumerate() {
            for (j, &b) in present.iter().enumerate() {
                if i != j {
                    *coincidence.entry((a, b)).or_default() += weight;
                }
            }
        }
    }

    if pairable == 0 {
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

    let observed_disagreement: f64 = coincidence
        .iter()
        .filter(|((a, b), _)| a != b)
        .map(|(_, &v)| v)
        .sum();

    let expected_disagreement: f64 = marginal
        .iter()
        .flat_map(|(a, &na)| marginal.iter().map(move |(b, &nb)| (a, b, na, nb)))
        .filter(|(a, b, _, _)| a != b)
        .map(|(_, _, na, nb)| na * nb)
        .sum::<f64>()
        / (n - 1.0);

    if expected_disagreement == 0.0 {
        // Everyone chose the same category throughout: no disagreement was possible.
        return Ok(1.0);
    }
    Ok(1.0 - observed_disagreement / expected_disagreement)
}
