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
    /// Ratings per item. Must be constant across items.
    n_per_item: usize,
    /// Pooled proportion of all assignments landing in each category.
    p: BTreeMap<Category, f64>,
}

impl CountMatrix {
    /// Build from complete ratings. Fleiss and AC1 both require a *constant* number of ratings
    /// per item — though the identity of the raters may vary from item to item, which is what
    /// makes them usable with a rotating annotation-overlap pool.
    fn build(r: &Ratings) -> Result<Self, Error> {
        if r.n_items() == 0 || r.n_raters() < 2 {
            return Err(Error::TooFew);
        }

        let mut counts = Vec::with_capacity(r.n_items());
        let mut n_per_item = None;

        for row in r.rows() {
            let row_counts = item_counts(row);
            let present: usize = row_counts.values().sum();
            if present < 2 {
                return Err(Error::TooFew);
            }
            if *n_per_item.get_or_insert(present) != present {
                return Err(Error::RaggedRatingCounts);
            }
            counts.push(row_counts);
        }

        let n_per_item = n_per_item.ok_or(Error::TooFew)?;
        let mut totals: BTreeMap<Category, usize> = BTreeMap::new();
        for (&cat, &c) in counts.iter().flatten() {
            *totals.entry(cat).or_default() += c;
        }

        let denom = (counts.len() * n_per_item) as f64;
        let p = totals
            .into_iter()
            .map(|(cat, total)| (cat, total as f64 / denom))
            .collect();

        Ok(Self {
            counts,
            n_per_item,
            p,
        })
    }

    /// Mean observed agreement: for each item, the fraction of rater *pairs* that concur.
    fn observed(&self) -> f64 {
        let per_item: f64 = self
            .counts
            .iter()
            .map(|row| pair_agreement(row, self.n_per_item))
            .sum();
        per_item / self.counts.len() as f64
    }

    fn n_categories(&self) -> usize {
        self.p.len()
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
    let chance: f64 = m.p.values().map(|p| p * p).sum();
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
    let q = m.n_categories();
    if q < 2 {
        // A single observed category: everyone agreed, and there is nothing to correct for.
        return Ok(1.0);
    }
    let spread: f64 = m.p.values().map(|p| p * (1.0 - p)).sum();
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
