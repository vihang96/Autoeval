//! The alignment report — `docs/DESIGN.md` §1.1.
//!
//! Domain-agnostic on purpose. It knows nothing about support tickets, health rubrics or
//! kernels: callers hand it computed facts plus the words for their own domain, and it renders
//! prose. `align` and the demo build the same type from different sources.
//!
//! Written for a lay reader: no coefficient is named in the narrative. Simplicity here means
//! plain vocabulary, not fewer facts — the counts, the comparison that gives a number meaning,
//! and the sample-size caveat all stay.

use autoeval_agreement::{Confusion, Estimate};
use std::fmt;

/// What the things being judged are called, so the prose reads naturally in any domain.
#[derive(Debug, Clone)]
pub struct Vocabulary {
    /// "ticket", "document", "response", "kernel".
    pub unit: String,
    /// "reviewer", "clinician", "annotator".
    pub rater: String,
    /// What the judge assigns: "category", "score", "verdict".
    pub verdict: String,
}

impl Default for Vocabulary {
    fn default() -> Self {
        Self {
            unit: "item".into(),
            rater: "reviewer".into(),
            verdict: "category".into(),
        }
    }
}

impl Vocabulary {
    /// Naive pluralisation. Callers with irregular nouns should pass the plural directly by
    /// setting `unit` to something that reads correctly, e.g. "analysis" -> "analyses".
    fn units(&self, n: usize) -> String {
        Self::plural(&self.unit, n)
    }

    fn raters(&self, n: usize) -> String {
        Self::plural(&self.rater, n)
    }

    fn plural(word: &str, n: usize) -> String {
        if n == 1 {
            word.to_string()
        } else {
            format!("{word}s")
        }
    }
}

/// Agreement between one pair of sources: how many matched, and the chance-corrected estimate.
#[derive(Debug, Clone)]
pub struct Pairing {
    pub matched: usize,
    pub total: usize,
    /// Chance-corrected. Which coefficient depends on whether the raters are exchangeable —
    /// the report never names it.
    pub corrected: Estimate,
    /// Raw agreement, whose interval is the one that describes the headline percentage.
    pub raw: Estimate,
}

impl Pairing {
    pub fn percent(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            100.0 * self.matched as f64 / self.total as f64
        }
    }
}

/// Everything the renderer needs. Optional fields are genuinely optional: a dataset with no
/// human labels has no ceiling, and a judge run once has no self-agreement.
#[derive(Debug, Clone)]
pub struct Report {
    pub title: String,
    pub vocabulary: Vocabulary,
    pub n_units: usize,
    pub n_raters: usize,
    pub repeats: usize,
    /// Display names indexed by category code.
    pub categories: Vec<String>,

    /// Judge against ground truth. The one thing every report has.
    pub judge_vs_truth: Pairing,
    /// Ground-truth raters against each other — the ceiling. Absent with a single rater.
    pub truth_ceiling: Option<Pairing>,
    /// How often repeated runs of the judge produced the same verdict. Absent if repeats < 2.
    pub judge_steady: Option<(usize, usize)>,
    /// Judge against itself across repeats. Shown in the detail section, never in the prose.
    pub judge_self: Option<Estimate>,
    /// Per-category detail. Meaningful for nominal verdicts; absent otherwise.
    pub confusion: Option<Confusion>,
}

/// A category the judge never assigns despite ground truth using it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlindSpot {
    pub category: String,
    pub missed: usize,
}

impl Report {
    pub fn label(&self, code: u16) -> &str {
        self.categories
            .get(code as usize)
            .map_or("?", String::as_str)
    }

    /// Categories ground truth uses that the judge never assigns. Found, not configured.
    pub fn blind_spots(&self) -> Vec<BlindSpot> {
        self.confusion
            .iter()
            .flat_map(Confusion::per_class)
            .filter(|m| m.recall == 0.0 && m.false_negatives > 0)
            .map(|m| BlindSpot {
                category: self.label(m.category).to_string(),
                missed: m.false_negatives,
            })
            .collect()
    }

    /// Judge performance as a share of what the ceiling allows. `None` without a ceiling.
    pub fn percent_of_ceiling(&self) -> Option<f64> {
        let ceiling = self.truth_ceiling.as_ref()?;
        if ceiling.corrected.point <= 0.0 {
            return None; // a ceiling at or below chance makes the ratio meaningless
        }
        Some(100.0 * self.judge_vs_truth.corrected.point / ceiling.corrected.point)
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v = &self.vocabulary;
        let units = v.units(self.n_units);

        writeln!(f, "\n\x1b[1m{}\x1b[0m", self.title)?;
        write!(
            f,
            "\x1b[2m{} {units} · {} {}",
            self.n_units,
            self.n_raters,
            v.raters(self.n_raters)
        )?;
        if self.repeats > 1 {
            write!(f, " · judge run {} times each", self.repeats)?;
        }
        writeln!(f, "\x1b[0m")?;

        // --- how often it was right -------------------------------------------------------
        let jt = &self.judge_vs_truth;
        writeln!(f, "\n\x1b[1m  How often the judge got it right\x1b[0m")?;
        writeln!(
            f,
            "  The judge agreed with a {} \x1b[1m{:.0}% of the time\x1b[0m — {} of {} checks.",
            v.rater,
            jt.percent(),
            jt.matched,
            jt.total
        )?;
        if self.n_raters > 1 {
            writeln!(
                f,
                "  Each {} was checked against all {} {}.",
                v.unit,
                self.n_raters,
                v.raters(self.n_raters)
            )?;
        }

        // --- is that good -----------------------------------------------------------------
        match (&self.truth_ceiling, self.percent_of_ceiling()) {
            (Some(ceiling), Some(pct)) => {
                writeln!(f, "\n\x1b[1m  Is that good?\x1b[0m")?;
                writeln!(
                    f,
                    "  Your {} only agree with each other on {} of {} {units}, so some are",
                    v.raters(self.n_raters),
                    ceiling.matched,
                    ceiling.total
                )?;
                writeln!(
                    f,
                    "  genuinely borderline and nobody would get them all \"right\". Measured"
                )?;
                writeln!(
                    f,
                    "  against what a careful person could realistically manage here, the judge"
                )?;
                writeln!(f, "  is doing \x1b[1m{pct:.0}% as well\x1b[0m.")?;
            }
            _ => {
                writeln!(f, "\n\x1b[1m  Is that good?\x1b[0m")?;
                writeln!(
                    f,
                    "  Unknown — with a single {} there is nothing to compare against. Two",
                    v.rater
                )?;
                writeln!(
                    f,
                    "  {} labelling the same {units} would show how much of the disagreement",
                    v.raters(2)
                )?;
                writeln!(
                    f,
                    "  is the judge and how much is the task being ambiguous."
                )?;
            }
        }

        // --- consistency ------------------------------------------------------------------
        if let Some((steady, of)) = self.judge_steady {
            writeln!(f, "\n\x1b[1m  Is it consistent?\x1b[0m")?;
            writeln!(
                f,
                "  Asked the same {} {} times, it gave the same answer on {steady} of {of}.",
                v.unit, self.repeats
            )?;
            writeln!(
                f,
                "  Its mistakes repeat rather than being random noise, so they can be traced"
            )?;
            writeln!(f, "  back to the prompt or the rubric.")?;
        }

        // --- blind spots ------------------------------------------------------------------
        let blind = self.blind_spots();
        writeln!(f, "\n\x1b[1m  Blind spots\x1b[0m")?;
        if blind.is_empty() {
            writeln!(
                f,
                "  None — the judge uses every {} at least sometimes.",
                v.verdict
            )?;
        } else {
            for b in &blind {
                writeln!(
                    f,
                    "  Your {} put {} {units} under \"{}\". The judge put none there — every",
                    v.raters(self.n_raters),
                    b.missed,
                    b.category
                )?;
                writeln!(f, "  one went somewhere else.")?;
            }
        }

        // --- trust ------------------------------------------------------------------------
        writeln!(f, "\n\x1b[1m  How much to trust this\x1b[0m")?;
        writeln!(
            f,
            "  {} {units} is a small sample. Run the same measurement on a different {}",
            self.n_units, self.n_units
        )?;
        writeln!(
            f,
            "  {units} and that {:.0}% could land anywhere between {:.0}% and {:.0}%.",
            jt.percent(),
            100.0 * jt.raw.ci.lo,
            100.0 * jt.raw.ci.hi
        )?;
        writeln!(f, "  Label more {units} to narrow it.")?;

        self.write_confusion(f)?;
        self.write_statistics(f)?;
        Ok(())
    }
}

impl Report {
    /// Per-category detail. Meaningful for nominal verdicts, skipped when there is no matrix.
    fn write_confusion(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(cm) = &self.confusion else {
            return Ok(());
        };
        let v = &self.vocabulary;

        writeln!(
            f,
            "\n\x1b[1m  Where the judge and the {} differ\x1b[0m\n",
            v.raters(self.n_raters)
        )?;
        // Widths come from the labels themselves. A fixed width silently breaks the table the
        // moment a category name is longer than the guess — which "needs escalation" is.
        let w = self.categories.iter().map(String::len).max().unwrap_or(8) + 3;
        let head = format!("{} said", v.rater);
        let lw = self
            .categories
            .iter()
            .map(String::len)
            .chain(std::iter::once(head.len()))
            .max()
            .unwrap_or(16)
            + 2;
        write!(f, "{head:>lw$}")?;
        for c in cm.categories() {
            write!(f, "{:>w$}", self.label(c))?;
        }
        writeln!(f, "   \x1b[2m(judge said)\x1b[0m")?;
        for truth in cm.categories() {
            write!(f, "{:>lw$}", self.label(truth))?;
            for pred in cm.categories() {
                let n = cm.count(truth, pred);
                if truth == pred {
                    write!(f, "\x1b[1m{n:>w$}\x1b[0m")?;
                } else if n > 0 {
                    write!(f, "\x1b[31m{n:>w$}\x1b[0m")?;
                } else {
                    write!(f, "{:>w$}", "·")?;
                }
            }
            writeln!(f)?;
        }
        writeln!(
            f,
            "\n\x1b[2m  bold = agreed, red = disagreed. read each row across.\x1b[0m"
        )?;

        writeln!(
            f,
            "\n  Per {}, how often the judge got it right:",
            v.verdict
        )?;
        let cw = self.categories.iter().map(String::len).max().unwrap_or(10) + 2;
        for m in cm.per_class() {
            let found = m.true_positives + m.false_negatives;
            let pct = if found == 0 {
                0.0
            } else {
                100.0 * m.true_positives as f64 / found as f64
            };
            writeln!(
                f,
                "    {:<cw$} caught {} of {} ({pct:.0}%)",
                self.label(m.category),
                m.true_positives,
                found
            )?;
        }
        Ok(())
    }

    /// The coefficients. Deliberately last: the prose above should stand without them.
    fn write_statistics(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "\n\x1b[1m  Statistics\x1b[0m  \x1b[2m(chance-corrected; 95% bootstrap intervals)\x1b[0m"
        )?;
        let rows = [
            ("judge vs itself", self.judge_self.as_ref()),
            (
                "raters vs each other",
                self.truth_ceiling.as_ref().map(|p| &p.corrected),
            ),
            ("judge vs raters", Some(&self.judge_vs_truth.corrected)),
        ];
        for (name, est) in rows {
            let Some(e) = est else { continue };
            writeln!(
                f,
                "    {name:<22} {:>6.3}  [{:.2}–{:.2}]",
                e.point, e.ci.lo, e.ci.hi
            )?;
        }
        if let Some(cm) = &self.confusion {
            writeln!(
                f,
                "    {:<22} {:>6.3}  \x1b[2mshare matched outright\x1b[0m",
                "accuracy",
                cm.accuracy()
            )?;
            writeln!(
                f,
                "    {:<22} {:>6.3}  \x1b[2mtreats every {} equally, so a missed rare one shows\x1b[0m",
                "macro F1",
                cm.macro_avg().f1,
                self.vocabulary.verdict
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use autoeval_agreement::{Metric, Ratings, agreement};

    fn est(rows: Vec<Vec<u16>>, m: Metric) -> Estimate {
        agreement(&Ratings::complete(rows).unwrap(), m).unwrap()
    }

    fn pairing(matched: usize, total: usize, rows: Vec<Vec<u16>>) -> Pairing {
        Pairing {
            matched,
            total,
            corrected: est(rows.clone(), Metric::CohenKappa),
            raw: est(rows, Metric::PercentAgreement),
        }
    }

    fn minimal() -> Report {
        Report {
            title: "test".into(),
            vocabulary: Vocabulary::default(),
            n_units: 4,
            n_raters: 1,
            repeats: 1,
            categories: vec!["a".into(), "b".into()],
            judge_vs_truth: pairing(3, 4, vec![vec![0, 0], vec![0, 0], vec![1, 1], vec![1, 0]]),
            truth_ceiling: None,
            judge_steady: None,
            judge_self: None,
            confusion: None,
        }
    }

    #[test]
    fn renders_without_a_ceiling_or_repeats() {
        let out = minimal().to_string();
        assert!(out.contains("How often the judge got it right"));
        // No ceiling: say so plainly rather than omitting the section or dividing by nothing.
        assert!(out.contains("Unknown"), "{out}");
        assert!(!out.contains("Is it consistent?"), "{out}");
    }

    #[test]
    fn percent_of_ceiling_needs_a_positive_ceiling() {
        let mut r = minimal();
        assert_eq!(r.percent_of_ceiling(), None);

        // A ceiling at or below chance makes the ratio meaningless rather than merely large.
        r.truth_ceiling = Some(pairing(
            2,
            4,
            vec![vec![0, 1], vec![1, 0], vec![0, 1], vec![1, 0]],
        ));
        assert_eq!(r.percent_of_ceiling(), None);
    }

    #[test]
    fn blind_spots_are_found_not_configured() {
        let mut r = minimal();
        let pairs: Vec<(Option<u16>, Option<u16>)> = std::iter::repeat_n((Some(0), Some(0)), 8)
            .chain(std::iter::repeat_n((Some(1), Some(0)), 3))
            .collect();
        r.confusion = Some(Confusion::from_pairs(&pairs).unwrap());

        let blind = r.blind_spots();
        assert_eq!(blind.len(), 1);
        assert_eq!(blind[0].category, "b");
        assert_eq!(blind[0].missed, 3);
        assert!(r.to_string().contains("The judge put none there"));
    }

    /// The vocabulary is what keeps this domain-agnostic — nothing says "ticket".
    #[test]
    fn vocabulary_carries_the_domain() {
        let mut r = minimal();
        r.vocabulary = Vocabulary {
            unit: "kernel".into(),
            rater: "engineer".into(),
            verdict: "grade".into(),
        };
        let out = r.to_string();
        assert!(out.contains("4 kernels"), "{out}");
        assert!(out.contains("agreed with a engineer"), "{out}");
        assert!(!out.to_lowercase().contains("ticket"), "{out}");
    }
}
