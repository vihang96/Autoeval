//! Milestone 1 checkpoint — `make demo`.
//!
//! The report renderer lives in `autoeval_core::Report` and knows nothing about any domain.
//! This example is only a data supplier: it computes the facts for two very different
//! scenarios and hands them to the same renderer. `align` will do exactly this from a real run.

use autoeval_agreement::{Category, Confusion, Metric, Ratings, agreement};
use autoeval_core::{Pairing, Report, Vocabulary};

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
    }
}

/// A deliberately different shape: one clinician, one judge pass, no ceiling and no repeats.
/// Nothing about the renderer changes — it says plainly what it cannot tell you.
fn clinical_review() -> Report {
    let pairs: Vec<Vec<Category>> = std::iter::repeat_n(vec![0, 0], 14)
        .chain(std::iter::repeat_n(vec![1, 1], 4))
        .chain(std::iter::repeat_n(vec![1, 0], 2))
        .collect();
    let n = pairs.len();
    let cm = Confusion::from_pairs(
        &pairs
            .iter()
            .map(|p| (Some(p[1]), Some(p[0])))
            .collect::<Vec<_>>(),
    )
    .unwrap();

    Report {
        title: "clinical answer safety check".into(),
        vocabulary: Vocabulary {
            unit: "response".into(),
            rater: "clinician".into(),
            verdict: "verdict".into(),
        },
        n_units: n,
        n_raters: 1,
        repeats: 1,
        categories: vec!["safe".into(), "needs escalation".into()],
        judge_vs_truth: pairing(pairs, false),
        truth_ceiling: None,
        judge_steady: None,
        judge_self: None,
        confusion: Some(cm),
    }
}

fn main() {
    print!("{}", support_tickets());
    println!("\n\x1b[2m{}\x1b[0m", "─".repeat(78));
    print!("{}", clinical_review());
    println!();
}
