//! Percentile bootstrap intervals.
//!
//! Resample *items* with replacement, recompute the statistic, take percentiles. Items are the
//! sampling unit because they're what's exchangeable — raters are fixed by design.

use crate::Ratings;
use rand::SeedableRng;
use rand::rngs::StdRng;

pub const DEFAULT_RESAMPLES: usize = 1000;
pub const DEFAULT_LEVEL: f64 = 0.95;

/// Fixed seed: a report that changes its confidence interval on re-run for no reason is a
/// report people stop trusting. Reproducibility beats fresh randomness here.
const SEED: u64 = 0x9E37_79B9_7F4A_7C15;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ci {
    pub lo: f64,
    pub hi: f64,
    pub level: f64,
    pub resamples: usize,
}

/// Percentile interval for `stat` over `ratings`.
///
/// Resamples where the statistic is undefined (all one category, too few items) are skipped
/// rather than counted as zero — treating "undefined" as 0.0 would drag the interval down and
/// silently understate agreement.
pub fn interval<F>(ratings: &Ratings, stat: F) -> Ci
where
    F: Fn(&Ratings) -> Option<f64>,
{
    let mut rng = StdRng::seed_from_u64(SEED);
    let mut values: Vec<f64> = Vec::with_capacity(DEFAULT_RESAMPLES);

    for _ in 0..DEFAULT_RESAMPLES {
        if let Some(v) = stat(&ratings.resample(&mut rng)) {
            values.push(v);
        }
    }

    if values.is_empty() {
        let point = stat(ratings).unwrap_or(f64::NAN);
        return Ci {
            lo: point,
            hi: point,
            level: DEFAULT_LEVEL,
            resamples: 0,
        };
    }

    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let tail = (1.0 - DEFAULT_LEVEL) / 2.0;

    Ci {
        lo: percentile(&values, tail),
        hi: percentile(&values, 1.0 - tail),
        level: DEFAULT_LEVEL,
        resamples: values.len(),
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    debug_assert!(!sorted.is_empty());
    let idx = (p * (sorted.len() - 1) as f64).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_hits_the_ends() {
        let v = vec![0.0, 1.0, 2.0, 3.0, 4.0];
        assert_eq!(percentile(&v, 0.0), 0.0);
        assert_eq!(percentile(&v, 1.0), 4.0);
    }

    #[test]
    fn interval_is_reproducible_across_runs() {
        let r = Ratings::complete(vec![vec![0, 0], vec![0, 1], vec![1, 1], vec![1, 0]]).unwrap();
        let f = |r: &Ratings| crate::nominal::percent_agreement(r).ok();
        assert_eq!(interval(&r, f), interval(&r, f));
    }
}
