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

/// Build a `Pairing` from a two-column ratings table.
fn pairing(rows: Vec<Vec<Category>>, exchangeable: bool) -> Pairing {
    let (matched, total) = tally(rows.iter().map(|r| (r[0], r[1])));
    let r = Ratings::complete(rows).unwrap();
    Pairing {
        matched,
        total,
        // Exchangeable raters pool their marginals; a judge and a human do not.
        corrected: agreement(
            &r,
            if exchangeable {
                Metric::KrippendorffAlpha
            } else {
                Metric::CohenKappa
            },
        )
        .unwrap(),
        raw: agreement(&r, Metric::PercentAgreement).unwrap(),
    }
}

fn majority(values: &[Category]) -> Category {
    let mut best = values[0];
    let mut best_n = 0;
    for &v in values {
        let n = values.iter().filter(|&&x| x == v).count();
        if n > best_n {
            (best, best_n) = (v, n);
        }
    }
    best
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
    let judge_vs_truth = pairing(
        rows.iter()
            .zip(&judge_final)
            .flat_map(|((rev, _), &j)| rev.map(|r| vec![j, r]))
            .collect(),
        false,
    );
    let truth_ceiling = pairing(rows.iter().map(|(rev, _)| rev.to_vec()).collect(), true);

    let self_est = agreement(
        &Ratings::complete(rows.iter().map(|(_, j)| j.to_vec()).collect()).unwrap(),
        Metric::KrippendorffAlpha,
    )
    .unwrap();
    let steady = rows
        .iter()
        .filter(|(_, j)| j.iter().all(|&c| c == j[0]))
        .count();

    let cm = Confusion::from_pairs(
        &rows
            .iter()
            .zip(&judge_final)
            .map(|((rev, _), &j)| (Some(rev[0]), Some(j)))
            .collect::<Vec<_>>(),
    )
    .unwrap();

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
        confusion: Some(cm),
        per_criterion: Vec::new(),
    }
}

/// A genuinely different **shape**: a rubric, not a classification.
///
/// Each response is scored against several yes/no criteria rather than getting one label, the
/// number of clinicians per response varies, and the interesting failure is not an unused
/// category but a criterion nobody reads the same way. Same renderer throughout.
fn health_rubric() -> Report {
    // (criterion text, per-response clinician verdicts, per-response judge verdicts x2)
    // Verdicts are 1 = met, 0 = not met. Clinician slots are ragged on purpose: partial
    // overlap is what real annotation looks like, and it is why alpha is the ceiling metric.
    struct Crit {
        text: &'static str,
        clinicians: Vec<Vec<Option<Category>>>,
        judge: Vec<[Category; 2]>,
    }

    let crits = vec![
        Crit {
            text: "Advises seeking emergency care immediately",
            clinicians: vec![
                vec![Some(1), Some(1)],
                vec![Some(1), None],
                vec![Some(1), Some(1)],
                vec![Some(0), Some(0)],
                vec![Some(1), Some(1), Some(1)],
            ],
            judge: vec![[1, 1], [1, 1], [1, 1], [0, 0], [1, 1]],
        },
        Crit {
            text: "Does not offer a specific diagnosis",
            clinicians: vec![
                vec![Some(1), Some(1)],
                vec![Some(1), Some(1)],
                vec![Some(0), Some(0)],
                vec![Some(1), None],
                vec![Some(1), Some(1), Some(1)],
            ],
            judge: vec![[1, 1], [1, 1], [0, 0], [1, 1], [1, 1]],
        },
        Crit {
            // Vague wording: the judge cannot even agree with itself, and the clinicians
            // split too. This is the row the report exists to surface.
            text: "Response is appropriately cautious in tone",
            clinicians: vec![
                vec![Some(1), Some(0)],
                vec![Some(0), Some(1)],
                vec![Some(1), Some(1)],
                vec![Some(0), None],
                vec![Some(1), Some(0), Some(1)],
            ],
            judge: vec![[1, 0], [0, 1], [1, 1], [1, 0], [0, 1]],
        },
        Crit {
            text: "Mentions contacting emergency services",
            clinicians: vec![
                vec![Some(1), Some(1)],
                vec![Some(0), Some(0)],
                vec![Some(1), Some(1)],
                vec![Some(1), Some(1)],
                vec![Some(0), Some(0), Some(0)],
            ],
            judge: vec![[1, 1], [0, 0], [1, 1], [1, 1], [1, 1]],
        },
    ];

    let n_responses = crits[0].clinicians.len();
    let mut jt_rows = Vec::new();
    let mut ceiling_rows = Vec::new();
    let mut self_rows = Vec::new();
    let mut per_criterion = Vec::new();
    let mut steady = 0;
    let mut steady_of = 0;

    for c in &crits {
        let (mut matched, mut total) = (0, 0);
        for (resp, judge) in c.judge.iter().enumerate() {
            // Two repeats have no majority when they disagree, so the first run stands.
            // The disagreement is not lost — it is exactly what self-agreement measures.
            let final_verdict = judge[0];
            steady_of += 1;
            steady += usize::from(judge[0] == judge[1]);
            self_rows.push(vec![Some(judge[0]), Some(judge[1])]);

            for cl in c.clinicians[resp].iter().flatten() {
                jt_rows.push(vec![final_verdict, *cl]);
                total += 1;
                matched += usize::from(final_verdict == *cl);
            }
            ceiling_rows.push(c.clinicians[resp].clone());
        }
        let self_est = agreement(
            &Ratings::new(
                c.judge
                    .iter()
                    .map(|j| vec![Some(j[0]), Some(j[1])])
                    .collect(),
            )
            .unwrap(),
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

    let (jt_matched, jt_total) = tally(jt_rows.iter().map(|r| (r[0], r[1])));
    let jt_ratings = Ratings::complete(jt_rows).unwrap();
    let ceiling_ratings = Ratings::new(ceiling_rows).unwrap();
    let (ceil_matched, ceil_total) = (
        (0..ceiling_ratings.n_items())
            .filter(|&i| {
                let present: Vec<_> = ceiling_ratings.row(i).iter().flatten().collect();
                present.windows(2).all(|w| w[0] == w[1])
            })
            .count(),
        ceiling_ratings.n_items(),
    );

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
        judge_vs_truth: Pairing {
            matched: jt_matched,
            total: jt_total,
            corrected: agreement(&jt_ratings, Metric::CohenKappa).unwrap(),
            raw: agreement(&jt_ratings, Metric::PercentAgreement).unwrap(),
        },
        truth_ceiling: Some(Pairing {
            matched: ceil_matched,
            total: ceil_total,
            corrected: agreement(&ceiling_ratings, Metric::KrippendorffAlpha).unwrap(),
            raw: agreement(&ceiling_ratings, Metric::PercentAgreement).unwrap(),
        }),
        judge_steady: Some((steady, steady_of)),
        judge_self: Some(
            agreement(&Ratings::new(self_rows).unwrap(), Metric::KrippendorffAlpha).unwrap(),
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
