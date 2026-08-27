//! `autoeval validate` — check hand-written files and say what they describe.
//!
//! The point is not that it passes. The point is the *echo*: after writing a dataset and a
//! judge by hand you should be able to see, without running anything or spending anything, how
//! many units were found, what the criteria resolve to on real samples, and how many judge
//! calls a run would cost. A file that parses but describes the wrong evaluation is the
//! expensive mistake, and it is invisible until this prints it back.

use autoeval_core::{Dataset, Judge, Sample, Split, criteria::Criterion, target};
use std::collections::BTreeMap;

const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const DIM: &str = "\x1b[2m";
const RESET: &str = "\x1b[0m";

/// Label column, chosen so the widest label (`criteria`) has a space after it.
const LABEL: usize = 11;

pub fn run(dataset: Option<String>, judge: Option<String>) -> anyhow::Result<()> {
    if dataset.is_none() && judge.is_none() {
        anyhow::bail!("nothing to validate — pass --dataset, --judge, or both");
    }

    let judge = judge.map(Judge::load).transpose()?;
    let dataset = dataset.map(Dataset::load).transpose()?;
    let mut warnings: Vec<String> = Vec::new();

    if let Some(j) = &judge {
        warnings.extend(j.warnings().iter().map(|w| w.to_string()));
    }

    if let Some(d) = &dataset {
        show_dataset(d, judge.as_ref());
    }
    if let Some(j) = &judge {
        show_judge(j);
    }
    if let (Some(d), Some(j)) = (&dataset, &judge) {
        show_work(d, j, &mut warnings)?;
    }

    println!();
    if warnings.is_empty() {
        println!("{GREEN}ok{RESET} — no problems found");
    } else {
        println!(
            "{YELLOW}ok, with {} to read{RESET}",
            plural(warnings.len(), "note")
        );
        for w in &warnings {
            println!("  {YELLOW}!{RESET} {w}");
        }
    }
    Ok(())
}

fn row(label: &str, value: impl AsRef<str>) {
    println!("    {label:LABEL$}{}", value.as_ref());
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("{n} {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// First 8 hex characters. Enough to tell two datasets apart by eye, which is all a person
/// reading a report needs; the full hash is what gets stored.
fn short(identity: &str) -> &str {
    &identity[..8.min(identity.len())]
}

fn show_dataset(d: &Dataset, judge: Option<&Judge>) {
    let unit = judge.map_or("sample", |j| j.vocabulary.unit.as_str());
    println!(
        "\n{GREEN}✓{RESET} dataset  {}  {DIM}{}{RESET}",
        d.path.display(),
        short(&d.identity)
    );
    row("units", plural(d.len(), unit));

    let splits: Vec<String> = [Split::Train, Split::Val, Split::Test]
        .iter()
        .filter_map(|s| match d.in_split(*s).count() {
            0 => None,
            n => Some(format!("{s} {n}")),
        })
        .collect();
    row("splits", splits.join(" · "));

    let tags = d.tag_values();
    if tags.is_empty() {
        row(
            "tags",
            format!("{DIM}none — nothing to slice the report by{RESET}"),
        );
    } else {
        let width = tags.keys().map(|k| k.len()).max().unwrap_or(0);
        for (i, (key, values)) in tags.iter().enumerate() {
            let list: Vec<&str> = values.iter().copied().collect();
            row(
                if i == 0 { "tags" } else { "" },
                format!("{key:width$}  {}", list.join(", ")),
            );
        }
    }

    let with_own: usize = d.samples.iter().filter(|s| s.criteria.is_some()).count();
    if with_own > 0 {
        row("per-sample", format!("{with_own} carry their own criteria"));
    }
    if !d.samples.iter().all(|s| s.attachments.is_empty()) {
        let n: usize = d.samples.iter().map(|s| s.attachments.len()).sum();
        row("attachments", plural(n, "file"));
    }
}

fn show_judge(j: &Judge) {
    println!(
        "\n{GREEN}✓{RESET} judge    {}  {DIM}{}{RESET}",
        j.path.display(),
        short(&j.identity)
    );
    row("id", &j.id);
    row(
        "model",
        match j.effort {
            Some(e) => format!("{} · {} · effort {e}", j.model, j.mode),
            None => format!("{} · {} · effort chosen by the backend", j.model, j.mode),
        },
    );
    row(
        "repeats",
        match j.repeats {
            1 => "1 — no self-agreement measured".to_string(),
            n => format!("{n}, collapsed by {} vote", j.vote),
        },
    );
    row(
        "prompt",
        match &j.prompt {
            Some(p) => p.display().to_string(),
            None => format!("{DIM}built-in template for `{}` mode{RESET}", j.mode),
        },
    );

    if j.criteria.is_empty() {
        row("criteria", "taken from each sample");
    } else {
        let width = j.criteria.iter().map(|c| c.id.len()).max().unwrap_or(0);
        for (i, c) in j.criteria.iter().enumerate() {
            row(
                if i == 0 { "criteria" } else { "" },
                format!(
                    "{:width$}  {DIM}{}{RESET}  → {}",
                    c.id,
                    describe(c),
                    c.target
                ),
            );
        }
    }
}

fn describe(c: &Criterion) -> String {
    if c.values.is_empty() {
        c.scale.to_string()
    } else {
        format!("{}: {}", c.scale, c.values.join(", "))
    }
}

/// What a run would actually ask for. This is where `[*]` stops being theoretical: a criterion
/// over `output.steps[*]` produces a different verdict count per sample, and the totals here
/// are the first place that shows up.
fn show_work(d: &Dataset, j: &Judge, warnings: &mut Vec<String>) -> anyhow::Result<()> {
    let mut per_criterion: BTreeMap<String, usize> = BTreeMap::new();
    let mut scored_on_nothing: Vec<String> = Vec::new();

    for sample in &d.samples {
        for c in criteria_for(sample, j) {
            let targets = target::expand(&c.target, sample).map_err(|e| {
                anyhow::anyhow!("{}: sample `{}`: {e}", d.path.display(), sample.id)
            })?;
            if targets.is_empty() {
                scored_on_nothing.push(format!("{} on `{}`", sample.id, c.id));
            }
            *per_criterion.entry(c.id.clone()).or_default() += targets.len();
        }
    }

    let verdicts: usize = per_criterion.values().sum();
    let calls = d.len() * j.repeats as usize;

    println!("\n  a run would ask for");
    let width = per_criterion.keys().map(|k| k.len()).max().unwrap_or(0);
    for (id, n) in &per_criterion {
        row("", format!("{id:width$}  {}", plural(*n, "target")));
    }
    row(
        "total",
        format!(
            "{} × {} repeats = {}",
            plural(verdicts, "verdict"),
            j.repeats,
            plural(verdicts * j.repeats as usize, "verdict")
        ),
    );
    row("calls", plural(calls, "judge call"));

    if !scored_on_nothing.is_empty() {
        warnings.push(format!(
            "{}: {} expands to zero targets, so nothing is scored there ({})",
            d.path.display(),
            plural(scored_on_nothing.len(), "criterion/sample pair"),
            scored_on_nothing.join(", ")
        ));
    }
    Ok(())
}

fn criteria_for<'a>(sample: &'a Sample, judge: &'a Judge) -> &'a [Criterion] {
    sample
        .criteria
        .as_deref()
        .unwrap_or(judge.criteria.as_slice())
}
