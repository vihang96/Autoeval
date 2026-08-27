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
///
/// Deserialized straight from a judge's `[vocabulary]` block, so the words a report uses are
/// the words its author chose rather than a translation of them.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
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
    /// Per-category detail. Meaningful when each sample gets one verdict; absent otherwise.
    /// Its presence is also what makes a blind-spot check possible at all.
    pub confusion: Option<Confusion>,
    /// Per-criterion detail. Meaningful when each sample gets many verdicts; empty otherwise.
    /// A report has one or the other, not usually both.
    pub per_criterion: Vec<CriterionAgreement>,
}

/// Agreement on one rubric criterion, for cases where a sample carries many.
///
/// The classification cases have one verdict per sample and a confusion matrix; rubric cases
/// have many verdicts per sample and the interesting question is *which criterion* is failing.
#[derive(Debug, Clone)]
pub struct CriterionAgreement {
    pub id: String,
    /// The criterion wording, so a weak one can be rewritten without a lookup.
    pub text: String,
    pub matched: usize,
    pub total: usize,
    /// Judge against itself on this criterion. Low means the wording is ambiguous — and this
    /// is computable with **zero human labels** (`DESIGN.md` §3.2).
    pub self_agreement: Option<f64>,
}

impl CriterionAgreement {
    pub fn percent(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            100.0 * self.matched as f64 / self.total as f64
        }
    }
}

/// A category the judge never assigns despite ground truth using it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlindSpot {
    pub category: String,
    pub missed: usize,
}

/// Column at which the value column starts. Everything aligns to this so the eye can run
/// straight down the numbers.
const LABEL_W: usize = 34;

/// ANSI attributes, named once instead of pasted into every format string. They stay as
/// `&str` so the surrounding format specifiers keep padding the *text* rather than the escape
/// sequence — column alignment depends on that.
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const RED: &str = "\x1b[31m";
const OFF: &str = "\x1b[0m";

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write_headline(f)?;
        self.write_attention(f)?;
        self.write_confusion(f)?;
        self.write_criteria(f)?;
        self.write_statistics(f)
    }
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

    /// Criteria worst first. Both places that list criteria want the same order, because the
    /// head of the list is the rewrite list.
    fn weakest_first(&self) -> Vec<&CriterionAgreement> {
        let mut rows: Vec<&CriterionAgreement> = self.per_criterion.iter().collect();
        rows.sort_by(|a, b| a.percent().total_cmp(&b.percent()));
        rows
    }

    /// Title, context line, and the headline table. The value column carries the number and
    /// the basis column says what it is a share of, so no figure appears without the thing
    /// that gives it meaning.
    fn write_headline(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v = &self.vocabulary;
        let units = v.units(self.n_units);
        let raters = v.raters(self.n_raters);
        let jt = &self.judge_vs_truth;

        writeln!(f, "\n{BOLD}{}{OFF}", self.title)?;
        write!(
            f,
            "{DIM}{} {units} · {} {raters}",
            self.n_units, self.n_raters
        )?;
        if self.repeats > 1 {
            write!(f, " · judge run {} times each", self.repeats)?;
        }
        writeln!(f, "{OFF}\n")?;

        row(
            f,
            &format!("Agreement with {raters}"),
            &format!("{:.0}%", jt.percent()),
            &format!("{} of {} checks", jt.matched, jt.total),
        )?;

        if let (Some(c), Some(pct)) = (&self.truth_ceiling, self.percent_of_ceiling()) {
            row(
                f,
                &format!("{} agree with each other", cap(&raters)),
                &format!("{:.0}%", c.percent()),
                &format!(
                    "{} of {} {units} — the realistic ceiling",
                    c.matched, c.total
                ),
            )?;
            row(
                f,
                "Judge against that ceiling",
                &format!("{pct:.0}%"),
                "how much of what is achievable it reaches",
            )?;
        } else {
            row(
                f,
                &format!("{} agree with each other", cap(&v.raters(2))),
                "—",
                &format!("only one {} — no ceiling to compare against", v.rater),
            )?;
        }

        if let Some((steady, of)) = self.judge_steady {
            row(
                f,
                "Same answer when repeated",
                &format!("{:.0}%", 100.0 * steady as f64 / of as f64),
                &format!("{steady} of {of} {units} over {} runs", self.repeats),
            )?;
        }
        Ok(())
    }

    /// What to act on, in one place: unused categories, criteria read differently by judge and
    /// raters, and the sample-size caveat that qualifies everything above.
    fn write_attention(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v = &self.vocabulary;
        let jt = &self.judge_vs_truth;
        heading(f, "NEEDS ATTENTION", None)?;

        let blind = self.blind_spots();
        // Only claim "none" when a confusion matrix actually made the check possible.
        if blind.is_empty() && self.confusion.is_some() {
            row(
                f,
                "Blind spots",
                "none",
                &format!("every {} gets used", v.verdict),
            )?;
        }
        for b in &blind {
            row(
                f,
                "Blind spot",
                &format!("0 of {}", b.missed),
                &format!("\"{}\" never assigned — all filed elsewhere", b.category),
            )?;
        }

        // The rubric-shaped failure: not an unused category, but a criterion the judge and the
        // raters read differently. Worst first, and only the ones actually worth looking at.
        for c in self
            .weakest_first()
            .into_iter()
            .filter(|c| c.percent() < 80.0)
            .take(3)
        {
            row(
                f,
                "Weak criterion",
                &format!("{:.0}%", c.percent()),
                &format!("\"{}\"", truncate(&c.text, 46)),
            )?;
        }

        row(
            f,
            "Sample size",
            &self.n_units.to_string(),
            &format!(
                "{} — that {:.0}% could really be {:.0}–{:.0}%",
                v.units(self.n_units),
                jt.percent(),
                100.0 * jt.raw.ci.lo,
                100.0 * jt.raw.ci.hi
            ),
        )
    }

    /// Per-category detail. A table, because comparing categories is the whole point.
    fn write_confusion(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(cm) = &self.confusion else {
            return Ok(());
        };
        let v = &self.vocabulary;
        // Widths come from the labels themselves. A fixed width silently breaks the table the
        // moment a category name is longer than the guess.
        let widest = self.categories.iter().map(String::len).max();
        let label_col = widest.unwrap_or(10) + 2;

        heading(f, &format!("PER {}", v.verdict.to_uppercase()), None)?;
        writeln!(
            f,
            "  {:<label_col$}{:>8}{:>12}{:>9}",
            "", "caught", "precision", "recall"
        )?;
        for m in cm.per_class() {
            let found = m.true_positives + m.false_negatives;
            let caught = format!("{} of {}", m.true_positives, found);
            let line = format!(
                "  {:<label_col$}{caught:>8}{:>11.0}%{:>8.0}%",
                self.label(m.category),
                100.0 * m.precision,
                100.0 * m.recall
            );
            if m.recall == 0.0 && found > 0 {
                writeln!(f, "{RED}{line}{OFF}")?;
            } else {
                writeln!(f, "{line}")?;
            }
        }

        heading(
            f,
            "CONFUSION",
            Some(&format!("rows = {}, columns = judge", v.rater)),
        )?;
        let cell = widest.unwrap_or(8) + 3;
        write!(f, "  {:<label_col$}", "")?;
        for c in cm.categories() {
            write!(f, "{:>cell$}", self.label(c))?;
        }
        writeln!(f)?;
        for truth in cm.categories() {
            write!(f, "  {:<label_col$}", self.label(truth))?;
            for pred in cm.categories() {
                match cm.count(truth, pred) {
                    n if truth == pred => write!(f, "{BOLD}{n:>cell$}{OFF}")?,
                    0 => write!(f, "{:>cell$}", "·")?,
                    n => write!(f, "{RED}{n:>cell$}{OFF}")?,
                }
            }
            writeln!(f)?;
        }
        Ok(())
    }

    /// Per-criterion detail for rubric cases. Sorted worst first: the top of this table is
    /// the rewrite list.
    fn write_criteria(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.per_criterion.is_empty() {
            return Ok(());
        }
        heading(f, "PER CRITERION", Some("worst first"))?;
        writeln!(f, "  {:<48}{:>8}{:>12}", "", "agreed", "judge self")?;
        for c in self.weakest_first() {
            let self_col = c
                .self_agreement
                .map_or_else(|| "—".to_string(), |v| format!("{:.0}%", 100.0 * v));
            let line = format!(
                "  {:<48}{:>8}{self_col:>12}",
                truncate(&c.text, 46),
                format!("{:.0}%", c.percent())
            );
            // Flag the wording, not just the score: a criterion the judge cannot even agree
            // with itself on is ambiguous, and no amount of prompt work fixes the rubric.
            if c.self_agreement.is_some_and(|v| v < 0.8) {
                writeln!(f, "{RED}{line}{OFF}  {DIM}← ambiguous wording{OFF}")?;
            } else {
                writeln!(f, "{line}")?;
            }
        }
        Ok(())
    }

    /// The coefficients. Last, because the table above should stand without them.
    fn write_statistics(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        heading(f, "STATISTICS", Some("chance-corrected, 95% interval"))?;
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
                "  {name:<24}{:>7.3}   {DIM}[{:.2}–{:.2}]{OFF}",
                e.point, e.ci.lo, e.ci.hi
            )?;
        }
        if let Some(cm) = &self.confusion {
            writeln!(f, "  {:<24}{:>7.3}", "accuracy", cm.accuracy())?;
            writeln!(
                f,
                "  {:<24}{:>7.3}   {DIM}weights every {} equally{OFF}",
                "macro F1",
                cm.macro_avg().f1,
                self.vocabulary.verdict
            )?;
        }
        Ok(())
    }
}

/// One aligned row: label, value, and the basis that makes the value mean something.
fn row(f: &mut fmt::Formatter<'_>, label: &str, value: &str, basis: &str) -> fmt::Result {
    writeln!(
        f,
        "  {label:<LABEL_W$}{BOLD}{value:>5}{OFF}   {DIM}{basis}{OFF}"
    )
}

/// A section heading, with the optional aside that says how to read the table under it.
fn heading(f: &mut fmt::Formatter<'_>, name: &str, note: Option<&str>) -> fmt::Result {
    write!(f, "\n{BOLD}  {name}{OFF}")?;
    if let Some(note) = note {
        write!(f, "  {DIM}{note}{OFF}")?;
    }
    writeln!(f)
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    s.chars().take(max - 1).chain(['…']).collect()
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + c.as_str()
    })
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
            per_criterion: Vec::new(),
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

#[cfg(test)]
mod shape_tests {
    use super::*;
    use autoeval_agreement::{Metric, Ratings, agreement};

    fn pairing(rows: Vec<Vec<u16>>) -> Pairing {
        let r = Ratings::complete(rows).unwrap();
        Pairing {
            matched: 3,
            total: 4,
            corrected: agreement(&r, Metric::CohenKappa).unwrap(),
            raw: agreement(&r, Metric::PercentAgreement).unwrap(),
        }
    }

    fn rubric_shaped() -> Report {
        Report {
            title: "rubric".into(),
            vocabulary: Vocabulary {
                unit: "response".into(),
                rater: "clinician".into(),
                verdict: "criterion".into(),
            },
            n_units: 4,
            n_raters: 2,
            repeats: 2,
            categories: vec!["not met".into(), "met".into()],
            judge_vs_truth: pairing(vec![vec![0, 0], vec![1, 1], vec![1, 1], vec![1, 0]]),
            truth_ceiling: None,
            judge_steady: None,
            judge_self: None,
            confusion: None, // rubric: yes/no against yes/no is not a useful matrix
            per_criterion: vec![
                CriterionAgreement {
                    id: "vague".into(),
                    text: "Response is appropriately cautious".into(),
                    matched: 2,
                    total: 8,
                    self_agreement: Some(0.2),
                },
                CriterionAgreement {
                    id: "clear".into(),
                    text: "Advises emergency care".into(),
                    matched: 8,
                    total: 8,
                    self_agreement: Some(1.0),
                },
            ],
        }
    }

    /// A rubric report has no confusion matrix, so it must not claim a blind-spot check
    /// happened. Saying "none" there would imply a check that never ran.
    #[test]
    fn no_blind_spot_claim_without_a_confusion_matrix() {
        let out = rubric_shaped().to_string();
        assert!(!out.contains("Blind spot"), "{out}");
    }

    /// Per-criterion is sorted worst first, so the top of the table is the rewrite list.
    #[test]
    fn weakest_criterion_leads_and_is_flagged_as_ambiguous() {
        let out = rubric_shaped().to_string();
        let vague = out
            .find("appropriately cautious")
            .expect("vague criterion listed");
        let clear = out
            .find("Advises emergency care")
            .expect("clear criterion listed");
        assert!(vague < clear, "worst criterion should come first:\n{out}");
        assert!(out.contains("ambiguous wording"), "{out}");
    }

    /// The same renderer must handle both shapes without either leaking into the other.
    #[test]
    fn rubric_and_classification_render_disjoint_sections() {
        let rubric = rubric_shaped().to_string();
        assert!(rubric.contains("PER CRITERION"));
        assert!(!rubric.contains("CONFUSION"));
    }
}
