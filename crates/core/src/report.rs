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

/// Column at which the value column starts. Everything aligns to this so the eye can run
/// straight down the numbers.
const LABEL_W: usize = 34;

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v = &self.vocabulary;
        let units = v.units(self.n_units);
        let jt = &self.judge_vs_truth;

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
        writeln!(f, "\x1b[0m\n")?;

        // --- the headline table -----------------------------------------------------------
        // Value column carries the number; basis column says what it is a share of, so no
        // figure appears without the thing that gives it meaning.
        row(
            f,
            &format!("Agreement with {}", v.raters(self.n_raters)),
            &format!("{:.0}%", jt.percent()),
            &format!("{} of {} checks", jt.matched, jt.total),
        )?;

        match (&self.truth_ceiling, self.percent_of_ceiling()) {
            (Some(c), Some(pct)) => {
                row(
                    f,
                    &format!("{} agree with each other", cap(&v.raters(self.n_raters))),
                    &format!("{:.0}%", c.percent()),
                    &format!(
                        "{} of {} {units} — the realistic ceiling",
                        c.matched, c.total
                    ),
                )?;
                row(
                    f,
                    "Judge against that ceiling",
                    &format!("{pct:.0}%",),
                    "how much of what is achievable it reaches",
                )?;
            }
            _ => {
                row(
                    f,
                    &format!("{} agree with each other", cap(&v.raters(2))),
                    "—",
                    &format!("only one {} — no ceiling to compare against", v.rater),
                )?;
            }
        }

        if let Some((steady, of)) = self.judge_steady {
            row(
                f,
                "Same answer when repeated",
                &format!("{:.0}%", 100.0 * steady as f64 / of as f64),
                &format!("{steady} of {of} {units} over {} runs", self.repeats),
            )?;
        }

        // --- things needing attention -----------------------------------------------------
        writeln!(f, "\n\x1b[1m  NEEDS ATTENTION\x1b[0m")?;
        let blind = self.blind_spots();
        if blind.is_empty() {
            row(
                f,
                "  Blind spots",
                "none",
                &format!("every {} gets used", v.verdict),
            )?;
        } else {
            for b in &blind {
                row(
                    f,
                    "Blind spot",
                    &format!("0 of {}", b.missed),
                    &format!("\"{}\" never assigned — all filed elsewhere", b.category),
                )?;
            }
        }
        row(
            f,
            "Sample size",
            &format!("{}", self.n_units),
            &format!(
                "{units} — that {:.0}% could really be {:.0}–{:.0}%",
                jt.percent(),
                100.0 * jt.raw.ci.lo,
                100.0 * jt.raw.ci.hi
            ),
        )?;

        self.write_confusion(f)?;
        self.write_statistics(f)?;
        Ok(())
    }
}

/// One aligned row: label, value, and the basis that makes the value mean something.
fn row(f: &mut fmt::Formatter<'_>, label: &str, value: &str, basis: &str) -> fmt::Result {
    writeln!(
        f,
        "  {label:<LABEL_W$}\x1b[1m{value:>5}\x1b[0m   \x1b[2m{basis}\x1b[0m"
    )
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(first) => first.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

impl Report {
    /// Per-category detail. A table, because comparing categories is the whole point.
    fn write_confusion(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(cm) = &self.confusion else {
            return Ok(());
        };
        let v = &self.vocabulary;
        // Widths come from the labels themselves. A fixed width silently breaks the table the
        // moment a category name is longer than the guess.
        let cw = self.categories.iter().map(String::len).max().unwrap_or(10) + 2;

        writeln!(f, "\n\x1b[1m  PER {}\x1b[0m", v.verdict.to_uppercase())?;
        writeln!(
            f,
            "  {:<cw$}{:>8}{:>12}{:>9}",
            "", "caught", "precision", "recall"
        )?;
        for m in cm.per_class() {
            let found = m.true_positives + m.false_negatives;
            let caught = format!("{} of {}", m.true_positives, found);
            let miss = m.recall == 0.0 && found > 0;
            let line = format!(
                "  {:<cw$}{caught:>8}{:>11.0}%{:>8.0}%",
                self.label(m.category),
                100.0 * m.precision,
                100.0 * m.recall
            );
            if miss {
                writeln!(f, "\x1b[31m{line}\x1b[0m")?;
            } else {
                writeln!(f, "{line}")?;
            }
        }

        writeln!(
            f,
            "\n\x1b[1m  CONFUSION\x1b[0m  \x1b[2mrows = {}, columns = judge\x1b[0m",
            v.rater
        )?;
        let w = self.categories.iter().map(String::len).max().unwrap_or(8) + 3;
        write!(f, "  {:<cw$}", "")?;
        for c in cm.categories() {
            write!(f, "{:>w$}", self.label(c))?;
        }
        writeln!(f)?;
        for truth in cm.categories() {
            write!(f, "  {:<cw$}", self.label(truth))?;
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
        Ok(())
    }

    /// The coefficients. Last, because the table above should stand without them.
    fn write_statistics(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "\n\x1b[1m  STATISTICS\x1b[0m  \x1b[2mchance-corrected, 95% interval\x1b[0m"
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
                "  {name:<24}{:>7.3}   \x1b[2m[{:.2}–{:.2}]\x1b[0m",
                e.point, e.ci.lo, e.ci.hi
            )?;
        }
        if let Some(cm) = &self.confusion {
            writeln!(f, "  {:<24}{:>7.3}", "accuracy", cm.accuracy())?;
            writeln!(
                f,
                "  {:<24}{:>7.3}   \x1b[2mweights every {} equally\x1b[0m",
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
        assert!(out.contains("Agreement with"), "{out}");
        // No ceiling: say so in the row rather than omitting it or dividing by nothing.
        assert!(out.contains("no ceiling to compare against"), "{out}");
        // No repeats: the consistency row is absent entirely.
        assert!(!out.contains("Same answer when repeated"), "{out}");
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
        assert!(r.to_string().contains("never assigned"), "{}", r);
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
        assert!(out.contains("Agreement with engineer"), "{out}");
        assert!(!out.to_lowercase().contains("ticket"), "{out}");
    }
}
