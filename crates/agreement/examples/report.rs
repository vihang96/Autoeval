//! Milestone 1 checkpoint — run with `make demo`.
//!
//! Prints the shape of report `autoeval align` will produce, using hand-built data instead of
//! a real judge run. No LLM calls, no API key, no database.
//!
//! The data is small enough to check by hand: 40 support tickets, two human annotators, and a
//! judge run three times. Every number below is computed from that table, not hardcoded — so
//! if the statistics are wrong, these numbers are wrong.

use autoeval_agreement::{Category, Confusion, Metric, Ratings, agreement};

const BILLING: Category = 0;
const TECHNICAL: Category = 1;
const OTHER: Category = 2;

fn label(c: Category) -> &'static str {
    match c {
        BILLING => "billing",
        TECHNICAL => "technical",
        _ => "other",
    }
}

/// One ticket: what each human said, and what the judge said on each of its three runs.
struct Ticket {
    alice: Category,
    bob: Category,
    judge: [Category; 3],
    count: usize,
}

/// A deliberately realistic support-triage table.
///
/// The interesting part is the third group: the judge systematically calls "other" tickets
/// "billing". That is the failure a single accuracy number hides and macro-F1 exposes.
fn tickets() -> Vec<Ticket> {
    vec![
        // Clear billing. Everyone agrees, every time.
        Ticket {
            alice: BILLING,
            bob: BILLING,
            judge: [BILLING, BILLING, BILLING],
            count: 25,
        },
        // Clear technical. Everyone agrees.
        Ticket {
            alice: TECHNICAL,
            bob: TECHNICAL,
            judge: [TECHNICAL, TECHNICAL, TECHNICAL],
            count: 8,
        },
        // Humans agree it's "other"; the judge reliably calls it billing. Systematic error.
        Ticket {
            alice: OTHER,
            bob: OTHER,
            judge: [BILLING, BILLING, BILLING],
            count: 3,
        },
        // Genuinely ambiguous: the humans disagree and the judge is unstable too.
        Ticket {
            alice: OTHER,
            bob: BILLING,
            judge: [BILLING, OTHER, BILLING],
            count: 2,
        },
        // Humans agree, but the judge wobbles on one of three runs.
        Ticket {
            alice: TECHNICAL,
            bob: TECHNICAL,
            judge: [TECHNICAL, BILLING, TECHNICAL],
            count: 2,
        },
    ]
}

/// Most common value, ties going to the first seen — how repeats collapse to one verdict.
fn majority(values: &[Category]) -> Category {
    let mut best = values[0];
    let mut best_n = 0;
    for &v in values {
        let n = values.iter().filter(|&&x| x == v).count();
        if n > best_n {
            best = v;
            best_n = n;
        }
    }
    best
}

fn main() {
    let rows: Vec<&Ticket> = tickets()
        .leak()
        .iter()
        .flat_map(|t| std::iter::repeat_n(t, t.count))
        .collect();

    println!("\n\x1b[1mautoeval — agreement checkpoint\x1b[0m");
    println!("hand-built data, no LLM calls. this is the shape `align` will print.\n");

    println!(
        "  {} support tickets, labelled billing / technical / other",
        rows.len()
    );
    println!("  raters: 2 humans (alice, bob) + 1 judge run 3 times\n");

    // ---- the three numbers ----------------------------------------------------------------
    // Each is the same agreement function over a different slice of raters.

    let judge_self = Ratings::complete(rows.iter().map(|t| t.judge.to_vec()).collect()).unwrap();
    let self_est = agreement(&judge_self, Metric::FleissKappa).unwrap();

    let humans = Ratings::complete(rows.iter().map(|t| vec![t.alice, t.bob]).collect()).unwrap();
    let human_est = agreement(&humans, Metric::CohenKappa).unwrap();

    // Judge vs human, pooled: each (judge verdict, one human's label) pair is an observation.
    let judge_final: Vec<Category> = rows.iter().map(|t| majority(&t.judge)).collect();
    let mut pooled = Vec::new();
    for (t, &j) in rows.iter().zip(&judge_final) {
        pooled.push(vec![j, t.alice]);
        pooled.push(vec![j, t.bob]);
    }
    let jh_est = agreement(&Ratings::complete(pooled).unwrap(), Metric::CohenKappa).unwrap();

    println!("\x1b[1mAGREEMENT\x1b[0m  (kappa, with 95% bootstrap interval)");
    row(
        "judge vs itself",
        &self_est,
        "ceiling set by judge instability",
    );
    row(
        "human vs human",
        &human_est,
        "ceiling set by task ambiguity",
    );
    row("judge vs human", &jh_est, "what you actually get");

    let ratio = jh_est.point / human_est.point;
    println!("\n  ratio judge-human / human-human: \x1b[1m{ratio:.2}\x1b[0m");
    println!(
        "  {}",
        verdict(&self_est.point, &human_est.point, &jh_est.point)
    );

    // ---- confusion ------------------------------------------------------------------------

    let pairs: Vec<(Option<Category>, Option<Category>)> = rows
        .iter()
        .zip(&judge_final)
        .map(|(t, &j)| (Some(t.alice), Some(j)))
        .collect();
    let cm = Confusion::from_pairs(&pairs).unwrap();

    println!("\n\x1b[1mCONFUSION\x1b[0m  (rows = alice, cols = judge)");
    print!("{:>12}", "");
    for c in cm.categories() {
        print!("{:>11}", label(c));
    }
    println!();
    for truth in cm.categories() {
        print!("{:>12}", label(truth));
        for pred in cm.categories() {
            print!("{:>11}", cm.count(truth, pred));
        }
        println!();
    }

    println!("\n  accuracy   {:.3}", cm.accuracy());
    let macro_avg = cm.macro_avg();
    println!(
        "  macro F1   {:.3}   <- lower than accuracy, and that gap is the point",
        macro_avg.f1
    );
    println!("\n  per class:");
    for m in cm.per_class() {
        println!(
            "    {:<10} precision {:.2}  recall {:.2}  f1 {:.2}",
            label(m.category),
            m.precision,
            m.recall,
            m.f1
        );
    }
    println!(
        "\n  read: the judge never predicts \"other\" — it calls those tickets billing.\n  \
         accuracy barely notices because billing dominates. macro F1 does."
    );

    // ---- why four statistics ---------------------------------------------------------------

    println!("\n\x1b[1mWHY FOUR STATISTICS\x1b[0m");
    println!("  a case where 90% of labels match but kappa reads as total failure:\n");

    let mut skewed = vec![vec![BILLING, BILLING]; 90];
    skewed.extend(std::iter::repeat_n(vec![BILLING, TECHNICAL], 5));
    skewed.extend(std::iter::repeat_n(vec![TECHNICAL, BILLING], 5));
    let skewed = Ratings::complete(skewed).unwrap();

    for (name, m) in [
        ("percent agreement", Metric::PercentAgreement),
        ("Cohen's kappa", Metric::CohenKappa),
        ("Gwet's AC1", Metric::GwetAc1),
    ] {
        let e = agreement(&skewed, m).unwrap();
        println!("    {name:<20} {:>7.3}", e.point);
    }
    println!(
        "\n  both raters chose billing 95% of the time, so kappa assumes they'd have\n  \
         agreed by luck anyway and scores near zero. AC1 doesn't make that assumption.\n  \
         with skewed data — which is most real eval data — you need both numbers."
    );
    println!();
}

fn row(name: &str, e: &autoeval_agreement::Estimate, note: &str) {
    println!(
        "  {name:<18} \x1b[1m{:>6.3}\x1b[0m  [{:.2}–{:.2}]   {note}",
        e.point, e.ci.lo, e.ci.hi
    );
}

fn verdict(self_k: &f64, human_k: &f64, jh: &f64) -> String {
    if jh >= &(human_k - 0.05) {
        "diagnosis: at ceiling — remaining disagreement is task ambiguity, not judge error.".into()
    } else if self_k < &0.8 {
        "diagnosis: the judge is unstable. fix variance first — it's cheap and needs no labels."
            .into()
    } else {
        "diagnosis: the judge is stable but biased. the rubric needs work.".into()
    }
}
