//! Confusion matrix and per-class precision / recall / F1.
//!
//! The primary output for nominal classification (`docs/DESIGN.md` §6). Macro averaging only:
//! on single-label multi-class, micro-P, micro-R, micro-F1 and accuracy are all the same
//! number, so reporting them separately is one value printed four times.

use crate::{Category, Error};
use std::collections::{BTreeMap, BTreeSet};

/// Counts of `(truth, predicted)` pairs.
///
/// "Truth" is whichever source is being treated as ground truth — `human` or `program`
/// (`docs/DESIGN.md` §4.2). "Predicted" is the judge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confusion {
    cells: BTreeMap<(Category, Category), usize>,
    categories: BTreeSet<Category>,
    total: usize,
}

/// Precision, recall and F1 for one category.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClassMetrics {
    pub category: Category,
    pub true_positives: usize,
    pub false_positives: usize,
    pub false_negatives: usize,
    pub precision: f64,
    pub recall: f64,
    pub f1: f64,
}

impl Confusion {
    /// Build from paired ratings. Pairs where either side is missing are skipped.
    pub fn from_pairs(pairs: &[(Option<Category>, Option<Category>)]) -> Result<Self, Error> {
        let mut cells: BTreeMap<(Category, Category), usize> = BTreeMap::new();
        let mut categories = BTreeSet::new();
        let mut total = 0;

        for (truth, predicted) in pairs {
            let (Some(t), Some(p)) = (truth, predicted) else {
                continue;
            };
            *cells.entry((*t, *p)).or_default() += 1;
            categories.insert(*t);
            categories.insert(*p);
            total += 1;
        }

        if total == 0 {
            return Err(Error::TooFew);
        }
        Ok(Self {
            cells,
            categories,
            total,
        })
    }

    pub fn count(&self, truth: Category, predicted: Category) -> usize {
        self.cells.get(&(truth, predicted)).copied().unwrap_or(0)
    }

    pub fn categories(&self) -> impl Iterator<Item = Category> + '_ {
        self.categories.iter().copied()
    }

    pub fn total(&self) -> usize {
        self.total
    }

    /// Fraction of pairs on the diagonal. Identical to micro-P, micro-R and micro-F1 here.
    pub fn accuracy(&self) -> f64 {
        let correct: usize = self.categories().map(|c| self.count(c, c)).sum();
        correct as f64 / self.total as f64
    }

    /// Column sum: how often `c` was predicted, right or wrong.
    fn times_predicted(&self, c: Category) -> usize {
        self.categories().map(|truth| self.count(truth, c)).sum()
    }

    /// Row sum: how often `c` was the truth, caught or missed.
    fn times_actual(&self, c: Category) -> usize {
        self.categories().map(|pred| self.count(c, pred)).sum()
    }

    pub fn per_class(&self) -> Vec<ClassMetrics> {
        self.categories()
            .map(|c| {
                let true_positives = self.count(c, c);
                let false_positives = self.times_predicted(c) - true_positives;
                let false_negatives = self.times_actual(c) - true_positives;

                let precision = ratio(true_positives, true_positives + false_positives);
                let recall = ratio(true_positives, true_positives + false_negatives);
                let f1 = if precision + recall > 0.0 {
                    2.0 * precision * recall / (precision + recall)
                } else {
                    0.0
                };

                ClassMetrics {
                    category: c,
                    true_positives,
                    false_positives,
                    false_negatives,
                    precision,
                    recall,
                    f1,
                }
            })
            .collect()
    }

    /// Unweighted mean across categories — the one that matters under class imbalance, since
    /// it refuses to let a dominant class hide failure on a rare one.
    pub fn macro_avg(&self) -> MacroAverages {
        let per = self.per_class();
        let k = per.len() as f64;
        MacroAverages {
            precision: per.iter().map(|m| m.precision).sum::<f64>() / k,
            recall: per.iter().map(|m| m.recall).sum::<f64>() / k,
            f1: per.iter().map(|m| m.f1).sum::<f64>() / k,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MacroAverages {
    pub precision: f64,
    pub recall: f64,
    pub f1: f64,
}

fn ratio(num: usize, den: usize) -> f64 {
    if den == 0 {
        0.0
    } else {
        num as f64 / den as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hand-derived 3x3 (rows = truth, cols = predicted):
    ///
    /// ```text
    ///        p0  p1  p2
    ///   t0:   5   1   0
    ///   t1:   2   4   1
    ///   t2:   0   1   3
    /// ```
    ///
    /// n = 17, accuracy = 12/17. Class 0: tp 5, fp 2, fn 1. Class 1: tp 4, fp 2, fn 3.
    /// Class 2: tp 3, fp 1, fn 1.
    fn three_by_three() -> Confusion {
        let counts: [((Category, Category), usize); 7] = [
            ((0, 0), 5),
            ((0, 1), 1),
            ((1, 0), 2),
            ((1, 1), 4),
            ((1, 2), 1),
            ((2, 1), 1),
            ((2, 2), 3),
        ];
        let pairs: Vec<_> = counts
            .into_iter()
            .flat_map(|((t, p), n)| std::iter::repeat_n((Some(t), Some(p)), n))
            .collect();
        Confusion::from_pairs(&pairs).unwrap()
    }

    #[test]
    fn counts_and_accuracy_match_hand_calculation() {
        let c = three_by_three();
        assert_eq!(c.total(), 17);
        assert_eq!(c.count(1, 0), 2);
        assert_eq!(c.count(0, 2), 0);
        assert!((c.accuracy() - 12.0 / 17.0).abs() < 1e-12);
    }

    #[test]
    fn per_class_metrics_match_hand_calculation() {
        let per = three_by_three().per_class();
        assert_eq!(per.len(), 3);

        assert_eq!(
            (
                per[0].true_positives,
                per[0].false_positives,
                per[0].false_negatives
            ),
            (5, 2, 1)
        );
        assert!((per[0].precision - 0.714_285_714_285_714).abs() < 1e-12);
        assert!((per[0].recall - 0.833_333_333_333_333).abs() < 1e-12);
        assert!((per[0].f1 - 0.769_230_769_230_769).abs() < 1e-12);

        assert!((per[1].precision - 0.666_666_666_666_667).abs() < 1e-12);
        assert!((per[1].f1 - 0.615_384_615_384_615).abs() < 1e-12);

        assert!((per[2].precision - 0.75).abs() < 1e-12);
        assert!((per[2].f1 - 0.75).abs() < 1e-12);
    }

    #[test]
    fn macro_averages_match_hand_calculation() {
        let m = three_by_three().macro_avg();
        assert!((m.precision - 0.710_317_460_317_460).abs() < 1e-12, "{m:?}");
        assert!((m.recall - 0.718_253_968_253_968).abs() < 1e-12, "{m:?}");
        assert!((m.f1 - 0.711_538_461_538_462).abs() < 1e-12, "{m:?}");
    }

    /// Macro averaging is in the design specifically so a dominant class can't hide failure
    /// on a rare one: here accuracy looks excellent while macro F1 exposes the problem.
    #[test]
    fn macro_average_exposes_what_accuracy_hides() {
        let mut pairs = vec![(Some(0), Some(0)); 98];
        pairs.push((Some(1), Some(0))); // both rare-class items missed
        pairs.push((Some(1), Some(0)));
        let c = Confusion::from_pairs(&pairs).unwrap();

        assert!((c.accuracy() - 0.98).abs() < 1e-12);
        let m = c.macro_avg();
        assert!(m.f1 < 0.55, "macro f1 {} should expose the miss", m.f1);
    }

    #[test]
    fn pairs_with_a_missing_side_are_skipped() {
        let pairs = vec![
            (Some(0), Some(0)),
            (Some(1), None),
            (None, Some(1)),
            (Some(1), Some(1)),
        ];
        assert_eq!(Confusion::from_pairs(&pairs).unwrap().total(), 2);
    }

    #[test]
    fn empty_input_errors_rather_than_dividing_by_zero() {
        assert!(matches!(Confusion::from_pairs(&[]), Err(Error::TooFew)));
    }
}
