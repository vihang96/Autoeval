//! Inter-rater agreement statistics.
//!
//! One function, sliced: [`agreement`] computes a metric over a [`Ratings`] matrix. The human
//! ceiling, judge self-agreement, and between-group comparison are all this function applied to
//! different subsets of raters — see `docs/DESIGN.md` §6.
//!
//! Pure: no I/O, no LLM calls, no API key needed to build or test.

use rand::Rng;

mod bootstrap;
mod confusion;
mod nominal;

pub use bootstrap::{Ci, DEFAULT_LEVEL, DEFAULT_RESAMPLES};
pub use confusion::{ClassMetrics, Confusion, MacroAverages};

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
        let n_raters = rows.first().map_or(0, Vec::len);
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

    /// Items in order, each row one item's ratings.
    pub fn rows(&self) -> impl Iterator<Item = &[Option<Category>]> {
        self.rows.iter().map(Vec::as_slice)
    }

    /// Keep only the given rater columns. This is how a caller takes the "humans only" or
    /// "judge repeats only" slice.
    pub fn select_raters(&self, raters: &[usize]) -> Result<Self, Error> {
        if raters.iter().any(|&r| r >= self.n_raters) {
            return Err(Error::NoSuchRater);
        }
        // Every row is built to the same width, so the raggedness check in `new` cannot fire.
        Ok(Self {
            rows: self
                .rows
                .iter()
                .map(|row| raters.iter().map(|&r| row[r]).collect())
                .collect(),
            n_raters: raters.len(),
        })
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
    /// Cohen's kappa. Exactly two raters, nominal, per-rater marginals.
    CohenKappa,
    /// Fleiss' kappa. Any rater count, constant ratings per item, pooled marginals.
    /// Generalises Scott's pi rather than Cohen's kappa — see `nominal::fleiss_kappa`.
    FleissKappa,
    /// Krippendorff's alpha, nominal. Any rater count, and **items may carry different
    /// numbers of ratings** — the statistic to reach for when annotation overlap is partial.
    KrippendorffAlpha,
    /// Gwet's AC1. Chance-corrected but robust to skewed marginals. Tolerates variable
    /// rating counts per item.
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
    /// Fleiss' kappa and AC1 need the same number of ratings on every item.
    RaggedRatingCounts,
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
            Self::RaggedRatingCounts => {
                write!(f, "every item must carry the same number of ratings")
            }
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
        Metric::FleissKappa => nominal::fleiss_kappa(ratings),
        Metric::KrippendorffAlpha => nominal::krippendorff_alpha(ratings),
        Metric::GwetAc1 => nominal::gwet_ac1(ratings),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two raters, two categories, given as cell counts in reading order:
    /// `(0,0)`, `(0,1)`, `(1,0)`, `(1,1)`.
    fn table_2x2(cells: [usize; 4]) -> Ratings {
        let rows = std::iter::zip([[0, 0], [0, 1], [1, 0], [1, 1]], cells)
            .flat_map(|(pair, n)| std::iter::repeat_n(pair.to_vec(), n))
            .collect();
        Ratings::complete(rows).unwrap()
    }

    /// 2x2 with a known answer: 20 (0,0), 5 (0,1), 10 (1,0), 15 (1,1).
    /// po = 35/50 = 0.70; pe = 0.5*0.6 + 0.5*0.4 = 0.50; kappa = 0.40.
    fn classic_2x2() -> Ratings {
        table_2x2([20, 5, 10, 15])
    }

    /// 90 (0,0), 5 (0,1), 5 (1,0), 0 (1,1). Both raters are 95/5, so pe = 0.905 exceeds
    /// po = 0.90 and kappa goes negative despite nine items in ten agreeing.
    fn paradox_90_5_5_0() -> Ratings {
        table_2x2([90, 5, 5, 0])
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
        let r = paradox_90_5_5_0();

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

    /// Hand-derived on the classic table: pooled p = (0.55, 0.45), so Fleiss chance =
    /// 0.505 and kappa = (0.70 - 0.505)/0.495 = 0.393939...
    ///
    /// Note this is NOT Cohen's 0.40. The two raters have different marginals (0.5/0.5 vs
    /// 0.6/0.4), and Fleiss pools them while Cohen does not. Both values are correct.
    #[test]
    fn fleiss_differs_from_cohen_when_marginals_differ() {
        let r = classic_2x2();
        let fleiss = point_estimate(&r, Metric::FleissKappa).unwrap();
        let cohen = point_estimate(&r, Metric::CohenKappa).unwrap();
        assert!((fleiss - 0.393_939_393_939_39).abs() < 1e-12, "{fleiss}");
        assert!((cohen - 0.40).abs() < 1e-12, "{cohen}");
        assert!(fleiss < cohen);
    }

    /// The cross-implementation check: where both raters share a marginal distribution,
    /// Fleiss' kappa and Cohen's kappa must agree exactly. Two independently written code
    /// paths forced to the same number — a stronger correctness signal than either fixture
    /// alone, since a transcription slip in one is unlikely to be mirrored in the other.
    #[test]
    fn fleiss_equals_cohen_when_marginals_match() {
        let r = paradox_90_5_5_0(); // both raters are 95/5
        let fleiss = point_estimate(&r, Metric::FleissKappa).unwrap();
        let cohen = point_estimate(&r, Metric::CohenKappa).unwrap();
        assert!(
            (fleiss - cohen).abs() < 1e-12,
            "fleiss {fleiss} vs cohen {cohen}"
        );
        assert!((fleiss - (-0.052_631_578_947_368)).abs() < 1e-9, "{fleiss}");
    }

    /// AC1 is in the set precisely because it survives the case that guts kappa: chance =
    /// (1/(2-1)) * (0.95*0.05 + 0.05*0.95) = 0.095, so AC1 = (0.90-0.095)/0.905 = 0.8895.
    #[test]
    fn ac1_survives_the_prevalence_paradox_that_guts_kappa() {
        let r = paradox_90_5_5_0();
        let ac1 = point_estimate(&r, Metric::GwetAc1).unwrap();
        let kappa = point_estimate(&r, Metric::CohenKappa).unwrap();
        assert!((ac1 - 0.889_502_762_430_939).abs() < 1e-9, "{ac1}");
        assert!(kappa < 0.0 && ac1 > 0.85, "ac1 {ac1} vs kappa {kappa}");
    }

    #[test]
    fn fleiss_handles_more_than_two_raters() {
        // 3 raters, 2 items, unanimous on both.
        let r = Ratings::complete(vec![vec![0, 0, 0], vec![1, 1, 1]]).unwrap();
        assert!((point_estimate(&r, Metric::FleissKappa).unwrap() - 1.0).abs() < 1e-12);
    }

    /// Verified against an independent implementation of the coincidence-matrix formula:
    /// alpha = 0.400000000 on the classic table, -0.047368421 on the paradox table.
    #[test]
    fn krippendorff_alpha_matches_hand_calculation() {
        let a = point_estimate(&classic_2x2(), Metric::KrippendorffAlpha).unwrap();
        assert!((a - 0.4).abs() < 1e-9, "{a}");
        let b = point_estimate(&paradox_90_5_5_0(), Metric::KrippendorffAlpha).unwrap();
        assert!((b - (-0.047_368_421_052_631)).abs() < 1e-9, "{b}");
    }

    /// **The requirement Fleiss cannot meet.** Real annotation has partial overlap, so items
    /// carry different numbers of ratings. Alpha handles that; Fleiss refuses it.
    #[test]
    fn alpha_accepts_variable_rater_counts_where_fleiss_refuses() {
        let r = Ratings::new(vec![
            vec![Some(0), Some(0), None],    // 2 raters
            vec![Some(0), Some(0), Some(0)], // 3 raters
            vec![Some(1), None, None],       // 1 rater — excluded as unpairable
            vec![Some(1), Some(1), None],    // 2 raters
            vec![Some(0), Some(1), Some(0)], // 3 raters
        ])
        .unwrap();

        // Cross-validated against evalica 0.4.2, an independent Krippendorff implementation
        // citing Krippendorff (2018) and (2006). It returns 0.571428571 for this exact table.
        let alpha = point_estimate(&r, Metric::KrippendorffAlpha).unwrap();
        assert!((alpha - 0.571_428_571_428_571).abs() < 1e-9, "{alpha}");

        assert!(matches!(
            point_estimate(&r, Metric::FleissKappa),
            Err(Error::RaggedRatingCounts)
        ));
        // AC1 tolerates it too, via per-item shares rather than pooled totals.
        assert!(point_estimate(&r, Metric::GwetAc1).is_ok());
    }

    /// Alpha and Fleiss measure the same thing by different chance models; alpha's `n - 1`
    /// small-sample correction is the only difference, so the gap shrinks as 1/N. Two
    /// independent implementations agreeing in the limit is a strong correctness signal.
    #[test]
    fn alpha_converges_to_fleiss_as_the_sample_grows() {
        let mut previous = f64::INFINITY;
        for mult in [1usize, 10, 100] {
            let r = table_2x2([20 * mult, 5 * mult, 10 * mult, 15 * mult]);
            let gap = (point_estimate(&r, Metric::KrippendorffAlpha).unwrap()
                - point_estimate(&r, Metric::FleissKappa).unwrap())
            .abs();
            assert!(gap < previous, "gap {gap} did not shrink from {previous}");
            previous = gap;
        }
        assert!(previous < 1e-4, "gap at N=5000 still {previous}");
    }

    #[test]
    fn ragged_rating_counts_are_rejected_not_guessed() {
        let r = Ratings::new(vec![
            vec![Some(0), Some(0), Some(1)],
            vec![Some(1), Some(1), None], // only two ratings
        ])
        .unwrap();
        assert!(matches!(
            point_estimate(&r, Metric::FleissKappa),
            Err(Error::RaggedRatingCounts)
        ));
    }
}
