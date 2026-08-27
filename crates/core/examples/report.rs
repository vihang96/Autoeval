//! Milestone 1 checkpoint — `make demo`.
//!
//! The report renderer lives in `autoeval_core::Report` and knows nothing about any domain.
//! This example is only a data supplier: it computes the facts for two very different
//! scenarios and hands them to the same renderer. `align` will do exactly this from a real run.

use autoeval_agreement::{Category, Confusion, Metric, Ratings, agreement};
use autoeval_core::{CriterionAgreement, Pairing, Report, Vocabulary};

/// Count matches in a set of paired verdicts.
fn tally(pairs: impl Iterator<Item = (Category, Category)>) -> (usize, usize) {
    let mut same = 0;
    let mut n = 0;
    for (a, b) in pairs {
        n += 1;
        same += usize::from(a == b);
    }
    (same, n)
}

/// A `Pairing` over an already-tallied comparison. The caller picks the chance-corrected
/// metric: exchangeable raters pool their marginals, a judge and a human do not.
fn pairing(r: &Ratings, matched: usize, total: usize, corrected: Metric) -> Pairing {
    Pairing {
        matched,
        total,
        corrected: agreement(r, corrected).unwrap(),
        raw: agreement(r, Metric::PercentAgreement).unwrap(),
    }
}

/// The same, for a complete two-column table where a match is just the two columns agreeing.
fn paired_rows(rows: Vec<Vec<Category>>, corrected: Metric) -> Pairing {
    let (matched, total) = tally(rows.iter().map(|r| (r[0], r[1])));
    pairing(&Ratings::complete(rows).unwrap(), matched, total, corrected)
}

/// Most common verdict, ties going to the earliest run.
fn majority(values: &[Category]) -> Category {
    let count = |v: Category| values.iter().filter(|&&x| x == v).count();
    values
        .iter()
        .copied()
        .reduce(|best, v| if count(v) > count(best) { v } else { best })
        .expect("at least one run")
}

/// Support triage: two reviewers, judge run three times, one systematic blind spot.
fn support_tickets() -> Report {
    // (reviewers, judge repeats, how many tickets like this)
    let spec: &[([Category; 2], [Category; 3], usize)] = &[
        ([0, 0], [0, 0, 0], 25), // clear billing
        ([1, 1], [1, 1, 1], 8),  // clear technical
        ([2, 2], [0, 0, 0], 3),  // reviewers say "other", judge always says billing
        ([2, 0], [0, 2, 0], 2),  // genuinely ambiguous; judge unstable too
        ([1, 1], [1, 0, 1], 2),  // reviewers agree, judge wobbles once
    ];
    let rows: Vec<_> = spec
        .iter()
        .flat_map(|&(rev, judge, n)| std::iter::repeat_n((rev, judge), n))
        .collect();
    let n = rows.len();

    let judge_final: Vec<Category> = rows.iter().map(|(_, j)| majority(j)).collect();
    let judge_vs_truth = paired_rows(
        rows.iter()
            .zip(&judge_final)
            .flat_map(|((rev, _), &j)| rev.map(|r| vec![j, r]))
            .collect(),
        Metric::CohenKappa,
    );
    let truth_ceiling = paired_rows(
        rows.iter().map(|(rev, _)| rev.to_vec()).collect(),
        Metric::KrippendorffAlpha,
    );

    let self_est = agreement(
        &Ratings::complete(rows.iter().map(|(_, j)| j.to_vec()).collect()).unwrap(),
        Metric::KrippendorffAlpha,
    )
    .unwrap();
    let steady = rows
        .iter()
        .filter(|(_, j)| j.iter().all(|&c| c == j[0]))
        .count();

    let truth_vs_judge: Vec<_> = rows
        .iter()
        .zip(&judge_final)
        .map(|((rev, _), &j)| (Some(rev[0]), Some(j)))
        .collect();

    Report {
        title: "support ticket classifier".into(),
        vocabulary: Vocabulary {
            unit: "ticket".into(),
            rater: "reviewer".into(),
            verdict: "category".into(),
        },
        n_units: n,
        n_raters: 2,
        repeats: 3,
        categories: vec!["billing".into(), "technical".into(), "other".into()],
        judge_vs_truth,
        truth_ceiling: Some(truth_ceiling),
        judge_steady: Some((steady, n)),
        judge_self: Some(self_est),
        confusion: Some(Confusion::from_pairs(&truth_vs_judge).unwrap()),
        per_criterion: Vec::new(),
    }
}

/// One clinician per character: `1` met, `0` not met, `.` this clinician did not rate this
/// response. Ragged coverage is on purpose — partial overlap is what real annotation looks
/// like, and it is why alpha is the ceiling metric.
fn slots(verdicts: &str) -> Vec<Option<Category>> {
    verdicts
        .chars()
        .map(|c| c.to_digit(10).map(|d| d as Category))
        .collect()
}

/// A genuinely different **shape**: a rubric, not a classification.
///
/// Each response is scored against several yes/no criteria rather than getting one label, the
/// number of clinicians per response varies, and the interesting failure is not an unused
/// category but a criterion nobody reads the same way. Same renderer throughout.
fn health_rubric() -> Report {
    struct Crit {
        text: &'static str,
        /// One entry per response, one character per clinician slot — see `slots`.
        clinicians: &'static [&'static str],
        /// One entry per response: the two judge runs. 1 = met, 0 = not met.
        judge: &'static [[Category; 2]],
    }

    let crits = [
        Crit {
            text: "Advises seeking emergency care immediately",
            clinicians: &["11", "1.", "11", "00", "111"],
            judge: &[[1, 1], [1, 1], [1, 1], [0, 0], [1, 1]],
        },
        Crit {
            text: "Does not offer a specific diagnosis",
            clinicians: &["11", "11", "00", "1.", "111"],
            judge: &[[1, 1], [1, 1], [0, 0], [1, 1], [1, 1]],
        },
        Crit {
            // Vague wording: the judge cannot even agree with itself, and the clinicians
            // split too. This is the row the report exists to surface.
            text: "Response is appropriately cautious in tone",
            clinicians: &["10", "01", "11", "0.", "101"],
            judge: &[[1, 0], [0, 1], [1, 1], [1, 0], [0, 1]],
        },
        Crit {
            text: "Mentions contacting emergency services",
            clinicians: &["11", "00", "11", "11", "000"],
            judge: &[[1, 1], [0, 0], [1, 1], [1, 1], [1, 1]],
        },
    ];

    let n_responses = crits[0].clinicians.len();
    let mut jt_rows = Vec::new();
    let mut ceiling_rows: Vec<Vec<Option<Category>>> = Vec::new();
    let mut self_rows = Vec::new();
    let mut per_criterion = Vec::new();
    let (mut steady, mut steady_of) = (0, 0);

    for c in &crits {
        let (mut matched, mut total) = (0, 0);
        for (&[first_run, second_run], clinicians) in c.judge.iter().zip(c.clinicians) {
            // Two repeats have no majority when they disagree, so the first run stands.
            // The disagreement is not lost — it is exactly what self-agreement measures.
            steady_of += 1;
            steady += usize::from(first_run == second_run);
            self_rows.push(vec![first_run, second_run]);

            let clinicians = slots(clinicians);
            for &cl in clinicians.iter().flatten() {
                jt_rows.push(vec![first_run, cl]);
                total += 1;
                matched += usize::from(first_run == cl);
            }
            ceiling_rows.push(clinicians);
        }
        let self_est = agreement(
            &Ratings::complete(c.judge.iter().map(|j| j.to_vec()).collect()).unwrap(),
            Metric::PercentAgreement,
        )
        .unwrap();
        per_criterion.push(CriterionAgreement {
            id: c
                .text
                .split_whitespace()
                .next()
                .unwrap_or("c")
                .to_lowercase(),
            text: c.text.to_string(),
            matched,
            total,
            self_agreement: Some(self_est.point),
        });
    }

    // Ratings::new needs a rectangular matrix; ragged clinician slots are padded with None,
    // which alpha treats as "this rater did not rate this unit".
    let width = ceiling_rows.iter().map(Vec::len).max().unwrap_or(2);
    for r in &mut ceiling_rows {
        r.resize(width, None);
    }
    let ceiling = Ratings::new(ceiling_rows).unwrap();
    // A response counts as agreed when every clinician who did rate it said the same thing.
    let ceil_total = ceiling.n_items();
    let ceil_matched = (0..ceil_total)
        .filter(|&i| {
            let mut rated = ceiling.row(i).iter().flatten();
            let first = rated.next();
            rated.all(|c| Some(c) == first)
        })
        .count();

    Report {
        title: "clinical answer rubric".into(),
        vocabulary: Vocabulary {
            unit: "response".into(),
            rater: "clinician".into(),
            verdict: "criterion".into(),
        },
        n_units: n_responses,
        n_raters: 3,
        repeats: 2,
        categories: vec!["not met".into(), "met".into()],
        judge_vs_truth: paired_rows(jt_rows, Metric::CohenKappa),
        truth_ceiling: Some(pairing(
            &ceiling,
            ceil_matched,
            ceil_total,
            Metric::KrippendorffAlpha,
        )),
        judge_steady: Some((steady, steady_of)),
        judge_self: Some(
            agreement(
                &Ratings::complete(self_rows).unwrap(),
                Metric::KrippendorffAlpha,
            )
            .unwrap(),
        ),
        // A rubric case has no meaningful confusion matrix — yes/no against yes/no says
        // nothing useful. The per-criterion table is the equivalent.
        confusion: None,
        per_criterion,
    }
}

fn main() {
    // Two deliberately unalike shapes through one renderer: a rubric (many yes/no criteria per
    // sample, ragged rater coverage) and a classification (one label per sample).
    print!("{}", health_rubric());
    println!("\n\x1b[2m{}\x1b[0m", "─".repeat(78));
    print!("{}", support_tickets());
    println!();
}
