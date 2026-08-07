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

/// One ticket: what each reviewer said, and what the judge said on each of its three runs.
///
/// Reviewers are positional here; in the real store they are rows keyed by a stable annotator
/// id, sorted so a given person is always the same "rater N" across every report.
struct Ticket {
    reviewers: [Category; 2],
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
            reviewers: [BILLING, BILLING],
            judge: [BILLING, BILLING, BILLING],
            count: 25,
        },
        // Clear technical. Everyone agrees.
        Ticket {
            reviewers: [TECHNICAL, TECHNICAL],
            judge: [TECHNICAL, TECHNICAL, TECHNICAL],
            count: 8,
        },
        // Humans agree it's "other"; the judge reliably calls it billing. Systematic error.
        Ticket {
            reviewers: [OTHER, OTHER],
            judge: [BILLING, BILLING, BILLING],
            count: 3,
        },
        // Genuinely ambiguous: the humans disagree and the judge is unstable too.
        Ticket {
            reviewers: [OTHER, BILLING],
            judge: [BILLING, OTHER, BILLING],
            count: 2,
        },
        // Humans agree, but the judge wobbles on one of three runs.
        Ticket {
            reviewers: [TECHNICAL, TECHNICAL],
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

/// How many of `pairs` match, as (matching, total).
fn tally(pairs: impl Iterator<Item = (Category, Category)>) -> (usize, usize) {
    let mut same = 0;
    let mut n = 0;
    for (a, b) in pairs {
        n += 1;
        if a == b {
            same += 1;
        }
    }
    (same, n)
}

fn pct(part: usize, whole: usize) -> f64 {
    100.0 * part as f64 / whole as f64
}

fn main() {
    let show_stats = std::env::args().any(|a| a == "--stats");
    let show_confusion = std::env::args().any(|a| a == "--confusion");

    let rows: Vec<&Ticket> = tickets()
        .leak()
        .iter()
        .flat_map(|t| std::iter::repeat_n(t, t.count))
        .collect();
    let n = rows.len();
    let judge_final: Vec<Category> = rows.iter().map(|t| majority(&t.judge)).collect();

    // Chance-corrected statistics drive the judgement; plain counts carry the explanation.
    let self_est = agreement(
        &Ratings::complete(rows.iter().map(|t| t.judge.to_vec()).collect()).unwrap(),
        Metric::KrippendorffAlpha,
    )
    .unwrap();
    // Reviewers are interchangeable annotators, so alpha (pooled marginals, any rater count)
    // is the right model. Judge-vs-human below uses Cohen, where the two are NOT exchangeable.
    let human_est = agreement(
        &Ratings::complete(rows.iter().map(|t| t.reviewers.to_vec()).collect()).unwrap(),
        Metric::KrippendorffAlpha,
    )
    .unwrap();
    let mut pooled = Vec::new();
    for (t, &j) in rows.iter().zip(&judge_final) {
        for &r in &t.reviewers {
            pooled.push(vec![j, r]);
        }
    }
    let pooled = Ratings::complete(pooled).unwrap();
    let jh_est = agreement(&pooled, Metric::CohenKappa).unwrap();
    // The headline is raw agreement, so its uncertainty band must come from raw agreement's
    // own bootstrap — not from kappa's, which describes a different quantity.
    let jh_raw = agreement(&pooled, Metric::PercentAgreement).unwrap();

    let (jh_same, jh_n) = tally(
        rows.iter()
            .zip(&judge_final)
            .flat_map(|(t, &j)| t.reviewers.map(|r| (j, r))),
    );
    let (hh_same, _) = tally(rows.iter().map(|t| (t.reviewers[0], t.reviewers[1])));
    let steady = rows
        .iter()
        .filter(|t| t.judge.iter().all(|&c| c == t.judge[0]))
        .count();
    let ceiling = 100.0 * jh_est.point / human_est.point;

    println!("\n\x1b[1mautoeval\x1b[0m — support ticket classifier");
    println!(
        "\x1b[2m{n} tickets · {} reviewers · judge run 3 times each\x1b[0m",
        rows[0].reviewers.len()
    );

    println!("\n\x1b[1m  How often the judge got it right\x1b[0m");
    println!(
        "  The judge agreed with a reviewer \x1b[1m{:.0}% of the time\x1b[0m — {jh_same} of {jh_n}",
        pct(jh_same, jh_n)
    );
    println!("  checks, since every ticket was checked against both reviewers.");

    println!("\n\x1b[1m  Is that good?\x1b[0m");
    println!(
        "  Your two reviewers only agree with each other on {hh_same} of {n} tickets, so some"
    );
    println!("  of these tickets are genuinely borderline and nobody would get them all");
    println!(
        "  \"right\". Measured against what a careful person could realistically manage here,"
    );
    println!("  the judge is doing \x1b[1m{ceiling:.0}% as well\x1b[0m.");

    println!("\n\x1b[1m  Is it consistent?\x1b[0m");
    println!("  Asked the same ticket three times, it gave the same answer on {steady} of {n}.");
    println!("  Its mistakes repeat rather than being random noise, so they can be traced");
    println!("  back to the prompt or the rubric.");

    // ---- problems, found rather than hardcoded ---------------------------------------------

    let pairs: Vec<(Option<Category>, Option<Category>)> = rows
        .iter()
        .zip(&judge_final)
        .map(|(t, &j)| (Some(t.reviewers[0]), Some(j)))
        .collect();
    let cm = Confusion::from_pairs(&pairs).unwrap();

    let blind: Vec<_> = cm
        .per_class()
        .into_iter()
        .filter(|m| m.recall == 0.0 && m.false_negatives > 0)
        .collect();

    if blind.is_empty() {
        println!("\n\x1b[1m  Blind spots\x1b[0m");
        println!("  None — the judge uses every category at least sometimes.");
    } else {
        println!("\n\x1b[1m  Blind spot\x1b[0m");
        for m in &blind {
            println!(
                "  Rater 1 filed {} tickets as \"{}\". The judge filed none there — it put",
                m.false_negatives,
                label(m.category)
            );
            println!("  every one of them somewhere else.");
        }
    }

    // ---- how much to trust this ------------------------------------------------------------

    println!("\n\x1b[1m  How much to trust this\x1b[0m");
    println!("  {n} tickets is a small sample. Run the same measurement on a different {n}");
    println!(
        "  tickets and that {:.0}% could land anywhere between {:.0}% and {:.0}%.",
        pct(jh_same, jh_n),
        100.0 * jh_raw.ci.lo,
        100.0 * jh_raw.ci.hi
    );
    println!("  Label more tickets to narrow it.");

    if show_confusion {
        confusion_detail(&cm);
    }
    if show_stats {
        stats_detail(&self_est, &human_est, &jh_est, &cm);
    }
    if !show_confusion || !show_stats {
        println!();
        if !show_confusion {
            println!("\x1b[2m  --confusion  per-category breakdown\x1b[0m");
        }
        if !show_stats {
            println!("\x1b[2m  --stats      the underlying statistics\x1b[0m");
        }
    }
    println!();
}

/// Per-category detail. Useful for classification, noise for most other shapes.
fn confusion_detail(cm: &Confusion) {
    println!("\n\x1b[1m  Where the judge and rater 1 differ\x1b[0m");
    print!("\n{:>16}", "rater 1 said");
    for c in cm.categories() {
        print!("{:>12}", label(c));
    }
    println!("   \x1b[2m(judge said)\x1b[0m");
    for truth in cm.categories() {
        print!("{:>16}", label(truth));
        for pred in cm.categories() {
            let n = cm.count(truth, pred);
            if truth == pred {
                print!("\x1b[1m{n:>12}\x1b[0m");
            } else if n > 0 {
                print!("\x1b[31m{n:>12}\x1b[0m");
            } else {
                print!("{:>12}", "·");
            }
        }
        println!();
    }
    println!("\n\x1b[2m  bold = agreed, red = disagreed. read each row across.\x1b[0m");

    println!("\n  Per category, how often the judge got it right:");
    for m in cm.per_class() {
        let found = m.true_positives + m.false_negatives;
        println!(
            "    {:<10} caught {} of {} ({:.0}%)",
            label(m.category),
            m.true_positives,
            found,
            if found == 0 {
                0.0
            } else {
                pct(m.true_positives, found)
            }
        );
    }
}

/// The raw statistics. Deliberately not the default view.
fn stats_detail(
    self_est: &autoeval_agreement::Estimate,
    human_est: &autoeval_agreement::Estimate,
    jh_est: &autoeval_agreement::Estimate,
    cm: &Confusion,
) {
    println!(
        "\n\x1b[1m  Statistics\x1b[0m  \x1b[2m(chance-corrected; 95% bootstrap intervals)\x1b[0m"
    );
    for (name, e, note) in [
        (
            "judge vs itself",
            self_est,
            "Krippendorff's alpha over 3 repeats",
        ),
        (
            "human vs human",
            human_est,
            "Krippendorff's alpha — exchangeable raters",
        ),
        (
            "judge vs human",
            jh_est,
            "Cohen's kappa — two distinct raters",
        ),
    ] {
        println!(
            "    {name:<22} {:>6.3}  [{:.2}–{:.2}]  \x1b[2m{note}\x1b[0m",
            e.point, e.ci.lo, e.ci.hi
        );
    }
    println!(
        "    {:<22} {:>6.3}  \x1b[2mshare of tickets matched outright\x1b[0m",
        "accuracy",
        cm.accuracy()
    );
    println!(
        "    {:<22} {:>6.3}  \x1b[2mlower than accuracy: a rare category is missed entirely\x1b[0m",
        "macro F1",
        cm.macro_avg().f1
    );

    println!("\n\x1b[2m    Why more than one number: on skewed data raw agreement misleads.");
    let mut skewed = vec![vec![BILLING, BILLING]; 90];
    skewed.extend(std::iter::repeat_n(vec![BILLING, TECHNICAL], 5));
    skewed.extend(std::iter::repeat_n(vec![TECHNICAL, BILLING], 5));
    let skewed = Ratings::complete(skewed).unwrap();
    for (name, m) in [
        ("raw agreement", Metric::PercentAgreement),
        ("Cohen's kappa", Metric::CohenKappa),
        ("Krippendorff's alpha", Metric::KrippendorffAlpha),
        ("Gwet's AC1", Metric::GwetAc1),
    ] {
        println!(
            "    {name:<22} {:>6.3}",
            agreement(&skewed, m).unwrap().point
        );
    }
    println!("    Same data. If a report showed only kappa you would bin a working judge.\x1b[0m");
}
