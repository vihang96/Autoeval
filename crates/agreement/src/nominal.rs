//! Nominal-scale agreement statistics.

use crate::{Category, Error, Ratings};
use std::collections::HashMap;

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

    for i in 0..r.n_items() {
        let present: Vec<Category> = r.row(i).iter().flatten().copied().collect();
        if present.len() < 2 {
            continue;
        }
        let pairs = present.len() * (present.len() - 1) / 2;
        let mut agreeing = 0usize;
        for a in 0..present.len() {
            for b in (a + 1)..present.len() {
                if present[a] == present[b] {
                    agreeing += 1;
                }
            }
        }
        total += agreeing as f64 / pairs as f64;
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
    let mut marg_a: HashMap<Category, f64> = HashMap::new();
    let mut marg_b: HashMap<Category, f64> = HashMap::new();

    for i in 0..r.n_items() {
        let (Some(a), Some(b)) = (r.row(i)[0], r.row(i)[1]) else {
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

    // Total agreement with a single category used by both raters: pe == 1, kappa undefined.
    // Report perfect agreement rather than NaN.
    if (1.0 - pe).abs() < f64::EPSILON {
        return Ok(if (po - 1.0).abs() < f64::EPSILON {
            1.0
        } else {
            0.0
        });
    }

    Ok((po - pe) / (1.0 - pe))
}
