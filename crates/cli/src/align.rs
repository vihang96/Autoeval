//! `autoeval align` — the three numbers, from stored data.
//!
//! Judge against itself, humans against each other, judge against humans. The first two are
//! ceilings: a judge cannot agree with people more reliably than it agrees with itself, and
//! people cannot be agreed with more closely than they agree with one another. A
//! judge-versus-human number read without them is the most common way to reach a wrong
//! conclusion about a judge (`DESIGN.md` §3).

use anyhow::bail;
use autoeval_agreement::{Category, Confusion, Estimate, Metric, Ratings, agreement};
use autoeval_core::verdict::Source;
use autoeval_core::{CriterionAgreement, Judge, Pairing, Report, Vote};
use autoeval_store::{Store, StoredAnnotation, StoredVerdict};
use std::collections::{BTreeMap, BTreeSet};

pub struct Options {
    pub judge: String,
    pub db: String,
    pub by: Option<String>,
}

/// The unit agreement is computed over: one question about one part of one sample.
type Cell = (String, String, String); // (sample_id, criterion, target)

pub async fn align(opts: Options) -> anyhow::Result<()> {
    let judge = Judge::load(&opts.judge)?;
    let store = Store::open(&opts.db).await?;

    let Some(run) = store.latest_run(&judge.id).await? else {
        bail!(
            "no runs found for judge `{}`. Run `autoeval run {}` first.",
            judge.id,
            opts.judge
        );
    };
    if run.judge_identity != judge.identity {
        eprintln!(
            "\x1b[33m!\x1b[0m the judge file has changed since this run; the report describes \
             the judge as it was, not as it is now"
        );
    }

    let verdicts = store.verdicts_for_run(&run.id).await?;
    let annotations = store.annotations().await?;
    if verdicts.is_empty() {
        bail!("run {} stored no verdicts", run.id);
    }

    let human = HumanLabels::build(&annotations);

    // Invariant 3. Without overlap there is no ceiling, and without a ceiling the
    // judge-versus-human number cannot be read at all — so this refuses rather than prints it.
    if human.overlapping == 0 {
        bail!(
            "no cell was labelled by more than one person, so there is no human ceiling.\n\
             Every other number needs it: 82% agreement means something different when two \
             people manage 95% than when they manage 84%.\n\
             Re-import annotations with deliberate overlap (CONTRACTS.md §5).",
        );
    }

    let judged = JudgeLabels::build(&verdicts, judge.vote);
    let report = assemble(&judge, &run.repeats, &judged, &human)?;
    print!("{report}");

    if let Some(key) = &opts.by {
        eprintln!(
            "\x1b[33m!\x1b[0m --by {key} is not implemented yet; the report above is unsliced"
        );
    }
    Ok(())
}

// -------------------------------------------------------------------------------------------
// collapsing
// -------------------------------------------------------------------------------------------

/// The judge's answers, one per cell, plus what the repeats did before being collapsed.
struct JudgeLabels {
    /// Collapsed verdict per cell. Absent when the vote did not resolve.
    settled: BTreeMap<Cell, String>,
    /// Every repeat's answer per cell, for self-agreement.
    repeats: BTreeMap<Cell, Vec<String>>,
    /// Cells where every repeat said the same thing, over cells with more than one repeat.
    steady: (usize, usize),
    unresolved: usize,
}

impl JudgeLabels {
    fn build(verdicts: &[StoredVerdict], vote: Vote) -> Self {
        let mut repeats: BTreeMap<Cell, Vec<String>> = BTreeMap::new();
        for v in verdicts
            .iter()
            .filter(|v| v.verdict.source == Source::Judge)
        {
            let Some(cat) = v.verdict.value.category() else {
                continue; // continuous: no category, and no v0.1 statistic that accepts one
            };
            repeats
                .entry((
                    v.sample_id.clone(),
                    v.verdict.criterion.clone(),
                    v.verdict.target.clone(),
                ))
                .or_default()
                .push(cat);
        }

        let mut settled = BTreeMap::new();
        let (mut agreed, mut multi, mut unresolved) = (0, 0, 0);
        for (cell, answers) in &repeats {
            if answers.len() > 1 {
                multi += 1;
                if answers.iter().all(|a| a == &answers[0]) {
                    agreed += 1;
                }
            }
            match collapse(answers, vote) {
                Some(v) => {
                    settled.insert(cell.clone(), v);
                }
                None => unresolved += 1,
            }
        }
        Self {
            settled,
            repeats,
            steady: (agreed, multi),
            unresolved,
        }
    }
}

/// Collapse repeats into one answer.
///
/// `None` means the vote did not resolve, and that cell is excluded with a counted reason
/// rather than resolved by guessing — an abstention is information about the judge.
fn collapse(answers: &[String], vote: Vote) -> Option<String> {
    let first = answers.first()?;
    let unanimous = answers.iter().all(|a| a == first);
    match vote {
        Vote::Unanimous => unanimous.then(|| first.clone()),
        Vote::Any => Some(first.clone()),
        Vote::Majority => {
            let mut counts: BTreeMap<&String, usize> = BTreeMap::new();
            for a in answers {
                *counts.entry(a).or_default() += 1;
            }
            let best = counts.values().copied().max()?;
            let mut winners = counts.iter().filter(|(_, n)| **n == best);
            let (winner, _) = winners.next()?;
            // A tie has no majority. With two repeats every disagreement is a tie, which is
            // exactly what the `repeats = 2` warning in `validate` is about.
            winners.next().is_none().then(|| (*winner).clone())
        }
    }
}

/// Human labels per cell, per rater.
struct HumanLabels {
    by_cell: BTreeMap<Cell, BTreeMap<String, String>>, // cell -> rater -> category
    raters: Vec<String>,
    overlapping: usize,
}

impl HumanLabels {
    fn build(annotations: &[StoredAnnotation]) -> Self {
        let mut by_cell: BTreeMap<Cell, BTreeMap<String, String>> = BTreeMap::new();
        let mut raters = BTreeSet::new();
        for a in annotations {
            let Some(cat) = a.value.category() else {
                continue;
            };
            raters.insert(a.rater_id.clone());
            by_cell
                .entry((a.sample_id.clone(), a.criterion.clone(), a.target.clone()))
                .or_default()
                .insert(a.rater_id.clone(), cat);
        }
        let overlapping = by_cell.values().filter(|r| r.len() > 1).count();
        Self {
            by_cell,
            raters: raters.into_iter().collect(),
            overlapping,
        }
    }

    /// The majority human answer for a cell. `None` on a tie — excluded rather than broken by
    /// rater order, which would silently privilege whoever sorts first.
    fn consensus(&self, cell: &Cell) -> Option<String> {
        let labels = self.by_cell.get(cell)?;
        let mut counts: BTreeMap<&String, usize> = BTreeMap::new();
        for v in labels.values() {
            *counts.entry(v).or_default() += 1;
        }
        let best = counts.values().copied().max()?;
        let mut winners = counts.iter().filter(|(_, n)| **n == best);
        let (w, _) = winners.next()?;
        winners.next().is_none().then(|| (*w).clone())
    }
}

// -------------------------------------------------------------------------------------------
// assembly
// -------------------------------------------------------------------------------------------

/// Maps category strings to the codes the statistics work in, and back for display.
#[derive(Default)]
struct Codebook {
    to_code: BTreeMap<String, Category>,
    names: Vec<String>,
}

impl Codebook {
    fn code(&mut self, name: &str) -> Category {
        if let Some(c) = self.to_code.get(name) {
            return *c;
        }
        let c = self.names.len() as Category;
        self.names.push(name.to_string());
        self.to_code.insert(name.to_string(), c);
        c
    }
}

fn pairing(rows: Vec<Vec<Option<Category>>>, corrected_by: Metric) -> anyhow::Result<Pairing> {
    let matched = rows
        .iter()
        .filter(|r| {
            let present: Vec<_> = r.iter().flatten().collect();
            present.len() > 1 && present.windows(2).all(|w| w[0] == w[1])
        })
        .count();
    let total = rows.len();
    let ratings = Ratings::new(rows)?;
    Ok(Pairing {
        matched,
        total,
        corrected: agreement(&ratings, corrected_by)?,
        raw: agreement(&ratings, Metric::PercentAgreement)?,
    })
}

fn assemble(
    judge: &Judge,
    repeats: &u32,
    judged: &JudgeLabels,
    human: &HumanLabels,
) -> anyhow::Result<Report> {
    let mut book = Codebook::default();

    // --- judge vs human, over cells both have settled on ---
    let mut paired: Vec<Vec<Option<Category>>> = Vec::new();
    let mut per_criterion_hits: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut samples = BTreeSet::new();
    let mut ties = 0usize;

    for (cell, j) in &judged.settled {
        let Some(h) = human.consensus(cell) else {
            if human.by_cell.contains_key(cell) {
                ties += 1;
            }
            continue;
        };
        samples.insert(cell.0.clone());
        let (jc, hc) = (book.code(j), book.code(&h));
        paired.push(vec![Some(jc), Some(hc)]);
        let e = per_criterion_hits.entry(cell.1.clone()).or_default();
        e.1 += 1;
        if jc == hc {
            e.0 += 1;
        }
    }

    if paired.is_empty() {
        bail!(
            "no cell has both a judge verdict and a human label. The annotations may address \
             different samples, criteria or targets than the run did."
        );
    }

    // Cohen's kappa: the judge and a human are distinct raters with their own habits, so the
    // chance term must use each one's own marginals.
    let judge_vs_truth = pairing(paired.clone(), Metric::CohenKappa)?;

    // --- human ceiling, over cells more than one person labelled ---
    // Krippendorff's alpha: annotators are exchangeable, and the number of them varies by cell.
    let ceiling_rows: Vec<Vec<Option<Category>>> = human
        .by_cell
        .values()
        .filter(|labels| labels.len() > 1)
        .map(|labels| {
            human
                .raters
                .iter()
                .map(|r| labels.get(r).map(|v| book.code(v)))
                .collect()
        })
        .collect();
    let truth_ceiling = (!ceiling_rows.is_empty())
        .then(|| pairing(ceiling_rows, Metric::KrippendorffAlpha))
        .transpose()?;

    // --- judge against itself ---
    let self_rows: Vec<Vec<Option<Category>>> = judged
        .repeats
        .values()
        .filter(|a| a.len() > 1)
        .map(|answers| answers.iter().map(|a| Some(book.code(a))).collect())
        .collect();
    let judge_self = (!self_rows.is_empty())
        .then(|| -> anyhow::Result<Estimate> {
            Ok(agreement(
                &Ratings::new(self_rows)?,
                Metric::KrippendorffAlpha,
            )?)
        })
        .transpose()
        .ok()
        .flatten();

    // --- per-category detail, only where each sample carries one verdict ---
    let one_per_sample = samples.len() == paired.len();
    let confusion = one_per_sample
        .then(|| {
            let pairs: Vec<_> = paired.iter().map(|r| (r[1], r[0])).collect();
            Confusion::from_pairs(&pairs).ok()
        })
        .flatten();

    // --- per-criterion detail, with self-agreement per criterion ---
    let mut self_by_criterion: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for ((_, criterion, _), answers) in &judged.repeats {
        if answers.len() < 2 {
            continue;
        }
        let e = self_by_criterion.entry(criterion.clone()).or_default();
        e.1 += 1;
        if answers.iter().all(|a| a == &answers[0]) {
            e.0 += 1;
        }
    }

    let per_criterion = judge
        .criteria
        .iter()
        .filter_map(|c| {
            let (matched, total) = *per_criterion_hits.get(&c.id)?;
            Some(CriterionAgreement {
                id: c.id.clone(),
                text: c.text.clone(),
                matched,
                total,
                self_agreement: self_by_criterion
                    .get(&c.id)
                    .filter(|(_, n)| *n > 0)
                    .map(|(a, n)| *a as f64 / *n as f64),
            })
        })
        .collect::<Vec<_>>();

    if judged.unresolved > 0 {
        eprintln!(
            "\x1b[33m!\x1b[0m {} cells excluded: the repeats did not resolve under `{}` voting",
            judged.unresolved, judge.vote
        );
    }
    if ties > 0 {
        eprintln!("\x1b[33m!\x1b[0m {ties} cells excluded: the annotators tied");
    }

    Ok(Report {
        title: format!("judge `{}` against human labels", judge.id),
        vocabulary: judge.vocabulary.clone(),
        n_units: samples.len(),
        n_raters: human.raters.len(),
        repeats: *repeats as usize,
        categories: book.names,
        judge_vs_truth,
        truth_ceiling,
        judge_steady: (judged.steady.1 > 0).then_some(judged.steady),
        judge_self,
        // A report has per-category detail or per-criterion detail, not usually both.
        per_criterion: if confusion.is_some() {
            Vec::new()
        } else {
            per_criterion
        },
        confusion,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> String {
        v.to_string()
    }

    #[test]
    fn majority_collapses_repeats_and_abstains_on_a_tie() {
        let three = [s("a"), s("b"), s("a")];
        assert_eq!(collapse(&three, Vote::Majority), Some(s("a")));

        // Two repeats that disagree have no majority — the case `validate` warns about.
        let two = [s("a"), s("b")];
        assert_eq!(collapse(&two, Vote::Majority), None);
        assert_eq!(collapse(&[s("a"), s("a")], Vote::Majority), Some(s("a")));
    }

    #[test]
    fn unanimous_requires_every_repeat_and_any_takes_the_first() {
        let split = [s("a"), s("a"), s("b")];
        assert_eq!(collapse(&split, Vote::Unanimous), None);
        assert_eq!(collapse(&split, Vote::Any), Some(s("a")));
        assert_eq!(collapse(&[s("a"), s("a")], Vote::Unanimous), Some(s("a")));
    }

    #[test]
    fn a_three_way_split_has_no_majority() {
        assert_eq!(collapse(&[s("a"), s("b"), s("c")], Vote::Majority), None);
    }

    // --- assembly, over data whose answers are known before the code runs ---

    use autoeval_core::verdict::{Repeat, Value, Verdict};
    use autoeval_store::{StoredAnnotation, StoredVerdict};

    fn jv(sample: &str, answers: &[&str]) -> Vec<StoredVerdict> {
        answers
            .iter()
            .enumerate()
            .map(|(i, a)| StoredVerdict {
                sample_id: sample.into(),
                verdict: Verdict {
                    criterion: "queue".into(),
                    target: "output.label".into(),
                    value: Value::Enum((*a).into()),
                    source: Source::Judge,
                    rationale: "r".into(),
                    repeat: Repeat::judge(i as u32),
                },
            })
            .collect()
    }

    fn hv(sample: &str, rater: &str, value: &str) -> StoredAnnotation {
        StoredAnnotation {
            sample_id: sample.into(),
            rater_id: rater.into(),
            group: "expert".into(),
            criterion: "queue".into(),
            target: "output.label".into(),
            value: Value::Enum(value.into()),
            elapsed_ms: 1000,
        }
    }

    fn a_judge() -> Judge {
        use autoeval_core::judge::{Aggregate, Filter, Mode};
        use autoeval_core::report::Vocabulary;
        Judge {
            id: "triage".into(),
            model: "m".into(),
            effort: None,
            mode: Mode::Classify,
            filter: Filter::All,
            repeats: 3,
            vote: Vote::Majority,
            prompt: None,
            vocabulary: Vocabulary::default(),
            criteria: vec![],
            aggregate: Aggregate::default(),
            path: "j.toml".into(),
            identity: "id".into(),
        }
    }

    /// Four cells, chosen so every number is computable by hand:
    ///
    /// | cell | judge repeats | steady | humans   | collapsed | matches |
    /// |------|---------------|--------|----------|-----------|---------|
    /// | s1   | a a a         | yes    | a, a     | a         | yes     |
    /// | s2   | b b b         | yes    | b, b     | b         | yes     |
    /// | s3   | a a a         | yes    | b, b     | a         | no      |
    /// | s4   | a b a         | no     | a, a     | a         | yes     |
    ///
    /// So: 3 of 4 agree with people, 3 of 4 are steady, and the two annotators never
    /// disagree — a ceiling of 4 of 4.
    #[test]
    fn the_three_numbers_match_a_hand_computed_table() {
        let mut verdicts = Vec::new();
        for (sample, answers) in [
            ("s1", ["a", "a", "a"]),
            ("s2", ["b", "b", "b"]),
            ("s3", ["a", "a", "a"]),
            ("s4", ["a", "b", "a"]),
        ] {
            verdicts.extend(jv(sample, &answers));
        }
        let humans: Vec<_> = [("s1", "a"), ("s2", "b"), ("s3", "b"), ("s4", "a")]
            .iter()
            .flat_map(|(s, v)| [hv(s, "r1", v), hv(s, "r2", v)])
            .collect();

        let judged = JudgeLabels::build(&verdicts, Vote::Majority);
        let human = HumanLabels::build(&humans);
        let report = assemble(&a_judge(), &3, &judged, &human).unwrap();

        assert_eq!(report.judge_vs_truth.matched, 3, "judge agrees on 3 of 4");
        assert_eq!(report.judge_vs_truth.total, 4);
        assert_eq!(
            report.judge_steady,
            Some((3, 4)),
            "s4 wobbles, the rest do not"
        );

        let ceiling = report.truth_ceiling.expect("two raters overlap everywhere");
        assert_eq!(
            (ceiling.matched, ceiling.total),
            (4, 4),
            "annotators never differ"
        );

        assert_eq!(report.n_units, 4);
        assert_eq!(report.n_raters, 2);
        assert!(report.confusion.is_some(), "one verdict per sample");
    }

    /// Invariant 3 in the assembly rather than the CLI: with no overlap there is no ceiling,
    /// and the report must not carry a `truth_ceiling` it did not measure.
    #[test]
    fn a_single_annotator_yields_no_ceiling() {
        let verdicts = jv("s1", &["a", "a", "a"]);
        let humans = vec![hv("s1", "r1", "a")];
        let judged = JudgeLabels::build(&verdicts, Vote::Majority);
        let human = HumanLabels::build(&humans);

        assert_eq!(
            human.overlapping, 0,
            "the CLI refuses on this before reporting"
        );
        let report = assemble(&a_judge(), &3, &judged, &human).unwrap();
        assert!(report.truth_ceiling.is_none());
    }

    /// Cells the annotators split evenly are excluded rather than broken by rater order, which
    /// would silently privilege whoever sorts first.
    #[test]
    fn an_annotator_tie_excludes_the_cell() {
        let mut verdicts = jv("s1", &["a", "a", "a"]);
        verdicts.extend(jv("s2", &["a", "a", "a"]));
        let humans = vec![
            hv("s1", "r1", "a"),
            hv("s1", "r2", "a"),
            hv("s2", "r1", "a"),
            hv("s2", "r2", "b"), // dead even
        ];
        let judged = JudgeLabels::build(&verdicts, Vote::Majority);
        let human = HumanLabels::build(&humans);
        let report = assemble(&a_judge(), &3, &judged, &human).unwrap();

        assert_eq!(
            report.judge_vs_truth.total, 1,
            "s2 is excluded, not guessed"
        );
    }
}
