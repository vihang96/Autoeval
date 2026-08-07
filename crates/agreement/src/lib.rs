//! Inter-rater agreement statistics.
//!
//! One function, sliced: [`agreement`] computes a metric over a [`Ratings`] matrix. The human
//! ceiling, judge self-agreement, and between-group comparison are all this function applied to
//! different subsets of raters — see `docs/DESIGN.md` §6.
//!
//! Pure: no I/O, no LLM calls, no API key needed to build or test.

use rand::Rng;

mod bootstrap;
mod nominal;

pub use bootstrap::{Ci, DEFAULT_LEVEL, DEFAULT_RESAMPLES};

/// A category code. Callers map their own labels to codes and back.
pub type Category = u16;

/// `ratings[item][rater]`, where `None` is a missing rating (a skipped or illegible item).
///
/// Rows are items; columns are raters. Every row has the same width.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ratings {
    rows: Vec<Vec<Option<Category>>>,
    n_raters: usize,
}

impl Ratings {
    /// Build from a rectangular matrix. Fails if rows have differing widths.
    pub fn new(rows: Vec<Vec<Option<Category>>>) -> Result<Self, Error> {
        let n_raters = rows.first().map(Vec::len).unwrap_or(0);
        if rows.iter().any(|r| r.len() != n_raters) {
            return Err(Error::Ragged);
        }
        Ok(Self { rows, n_raters })
    }

    /// Build from complete (no missing) ratings.
    pub fn complete(rows: Vec<Vec<Category>>) -> Result<Self, Error> {
        Self::new(
            rows.into_iter()
                .map(|r| r.into_iter().map(Some).collect())
                .collect(),
        )
    }

    pub fn n_items(&self) -> usize {
        self.rows.len()
    }

    pub fn n_raters(&self) -> usize {
        self.n_raters
    }

    pub fn row(&self, i: usize) -> &[Option<Category>] {
        &self.rows[i]
    }

    /// Keep only the given rater columns. This is how a caller takes the "humans only" or
    /// "judge repeats only" slice.
    pub fn select_raters(&self, raters: &[usize]) -> Result<Self, Error> {
        if raters.iter().any(|&r| r >= self.n_raters) {
            return Err(Error::NoSuchRater);
        }
        Self::new(
            self.rows
                .iter()
                .map(|row| raters.iter().map(|&r| row[r]).collect())
                .collect(),
        )
    }

    /// Resample items with replacement — the bootstrap step.
    fn resample<R: Rng + ?Sized>(&self, rng: &mut R) -> Self {
        let n = self.rows.len();
        let rows = (0..n)
            .map(|_| self.rows[rng.random_range(0..n)].clone())
            .collect();
        Self {
            rows,
            n_raters: self.n_raters,
        }
    }
}

/// Which statistic to compute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    /// Observed agreement, uncorrected for chance. Makes the prevalence paradox visible.
    PercentAgreement,
    /// Cohen's kappa. Exactly two raters, nominal.
    CohenKappa,
    /// Krippendorff's alpha, nominal difference function. Any rater count, tolerates missing.
    KrippendorffAlpha,
    /// Gwet's AC1. Chance-corrected but robust to skewed marginals.
    GwetAc1,
}

/// A point estimate and its interval. The interval is part of the type: invariant #7 in
/// `docs/DESIGN.md` §8 says no bare point estimates, so it cannot be omitted.
#[derive(Debug, Clone, PartialEq)]
pub struct Estimate {
    pub point: f64,
    pub ci: Ci,
    pub n_items: usize,
    pub n_raters: usize,
}

/// Hand-written rather than derived: this crate depends only on `rand`, which is what keeps it
/// independently publishable (`docs/STACK.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Rows had differing widths.
    Ragged,
    NoSuchRater,
    /// The metric needs more items or raters than were supplied.
    TooFew,
    /// Cohen's kappa is defined for exactly two raters.
    NeedsExactlyTwoRaters,
    /// Implemented in a later milestone.
    NotImplemented(Metric),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ragged => write!(f, "ratings rows have differing widths"),
            Self::NoSuchRater => write!(f, "rater index out of range"),
            Self::TooFew => write!(f, "not enough items or raters for this metric"),
            Self::NeedsExactlyTwoRaters => {
                write!(f, "Cohen's kappa requires exactly two raters")
            }
            Self::NotImplemented(m) => write!(f, "{m:?} is not implemented yet"),
        }
    }
}

impl std::error::Error for Error {}

/// Compute `metric` over `ratings`, with a bootstrap interval.
pub fn agreement(ratings: &Ratings, metric: Metric) -> Result<Estimate, Error> {
    let point = point_estimate(ratings, metric)?;
    let ci = bootstrap::interval(ratings, |r| point_estimate(r, metric).ok());
    Ok(Estimate {
        point,
        ci,
        n_items: ratings.n_items(),
        n_raters: ratings.n_raters(),
    })
}

fn point_estimate(ratings: &Ratings, metric: Metric) -> Result<f64, Error> {
    match metric {
        Metric::PercentAgreement => nominal::percent_agreement(ratings),
        Metric::CohenKappa => nominal::cohen_kappa(ratings),
        // Milestone 1 continues: alpha tolerates missing data, AC1 survives skew.
        Metric::KrippendorffAlpha | Metric::GwetAc1 => Err(Error::NotImplemented(metric)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2x2 with a known answer: 20 (0,0), 5 (0,1), 10 (1,0), 15 (1,1).
    /// po = 35/50 = 0.70; pe = 0.5*0.6 + 0.5*0.4 = 0.50; kappa = 0.40.
    fn classic_2x2() -> Ratings {
        let mut rows = Vec::new();
        rows.extend(std::iter::repeat_n(vec![0, 0], 20));
        rows.extend(std::iter::repeat_n(vec![0, 1], 5));
        rows.extend(std::iter::repeat_n(vec![1, 0], 10));
        rows.extend(std::iter::repeat_n(vec![1, 1], 15));
        Ratings::complete(rows).unwrap()
    }

    #[test]
    fn percent_agreement_matches_hand_calculation() {
        let e = agreement(&classic_2x2(), Metric::PercentAgreement).unwrap();
        assert!((e.point - 0.70).abs() < 1e-12, "got {}", e.point);
        assert_eq!(e.n_items, 50);
    }

    #[test]
    fn cohen_kappa_matches_hand_calculation() {
        let e = agreement(&classic_2x2(), Metric::CohenKappa).unwrap();
        assert!((e.point - 0.40).abs() < 1e-12, "got {}", e.point);
    }

    #[test]
    fn estimate_always_carries_an_interval() {
        let e = agreement(&classic_2x2(), Metric::CohenKappa).unwrap();
        assert!(e.ci.lo <= e.point && e.point <= e.ci.hi, "{:?}", e.ci);
        assert!(e.ci.resamples > 0);
    }

    #[test]
    fn perfect_agreement_is_one() {
        let r = Ratings::complete(vec![vec![0, 0], vec![1, 1], vec![0, 0], vec![1, 1]]).unwrap();
        assert!((point_estimate(&r, Metric::PercentAgreement).unwrap() - 1.0).abs() < 1e-12);
        assert!((point_estimate(&r, Metric::CohenKappa).unwrap() - 1.0).abs() < 1e-12);
    }

    /// The prevalence paradox, which is why AC1 is in the design at all: 90 (0,0), 5 (0,1),
    /// 5 (1,0), 0 (1,1). Both raters are 95/5 skewed, so pe = 0.905 exceeds po = 0.90 and
    /// kappa goes *negative* despite nine items in ten agreeing.
    ///
    /// Note that skew alone isn't sufficient — 95/1/1/3 is more skewed still and yields
    /// kappa 0.74. The paradox needs the disagreements to be about what chance predicts.
    #[test]
    fn skewed_marginals_collapse_kappa_despite_high_agreement() {
        let mut rows = vec![vec![0, 0]; 90];
        rows.extend(std::iter::repeat_n(vec![0, 1], 5));
        rows.extend(std::iter::repeat_n(vec![1, 0], 5));
        let r = Ratings::complete(rows).unwrap();

        let pa = point_estimate(&r, Metric::PercentAgreement).unwrap();
        let k = point_estimate(&r, Metric::CohenKappa).unwrap();
        assert!((pa - 0.90).abs() < 1e-12, "percent agreement {pa}");
        assert!((k - (-0.0526315789473684)).abs() < 1e-9, "kappa {k}");
        assert!(
            k < 0.0 && pa > 0.89,
            "the paradox: {pa} agreement, {k} kappa"
        );
    }

    #[test]
    fn select_raters_takes_a_slice() {
        let r = Ratings::complete(vec![vec![0, 1, 0], vec![1, 1, 1]]).unwrap();
        let judge_only = r.select_raters(&[0, 2]).unwrap();
        assert_eq!(judge_only.n_raters(), 2);
        assert_eq!(judge_only.row(0), &[Some(0), Some(0)]);
    }

    #[test]
    fn unimplemented_metrics_error_rather_than_panic() {
        let r = classic_2x2();
        assert!(matches!(
            agreement(&r, Metric::GwetAc1),
            Err(Error::NotImplemented(Metric::GwetAc1))
        ));
    }
}
