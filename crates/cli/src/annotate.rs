//! `autoeval annotate import` — read human labels from JSONL.
//!
//! Deliberately ahead of the annotation UI. It unblocks `align` without building a web app, and
//! the UI is the biggest schedule risk in the project — getting a real report out first means
//! the UI later replaces a working path rather than gating one (`DESIGN.md` §9).

use anyhow::bail;
use autoeval_core::criteria::Criterion;
use autoeval_core::verdict::Value;
use autoeval_core::{Annotations, Judge, Raters};
use autoeval_store::Store;

pub struct Options {
    pub path: String,
    pub judge: String,
    pub raters: Option<String>,
    pub db: String,
}

pub async fn import(opts: Options) -> anyhow::Result<()> {
    let judge = Judge::load(&opts.judge)?;
    let annotations = Annotations::load(&opts.path)?;
    let store = Store::open(&opts.db).await?;

    if let Some(p) = &opts.raters {
        let raters = Raters::load(p)?;
        let n = store
            .upsert_raters(raters.0.into_values().collect())
            .await?;
        println!("  {n} raters registered from {p}");
    }

    // Values are checked against the judge's declared scales here, because this is the first
    // point where both are known. An annotation typed differently from the judge's verdicts
    // would otherwise reach the statistics as a category that can never match.
    let mut typed = Vec::with_capacity(annotations.items.len());
    let mut problems = Vec::new();

    for (i, a) in annotations.items.iter().enumerate() {
        let line = i + 1;
        let Some(c) = find_criterion(&judge, &a.criterion) else {
            problems.push(format!(
                "line {line}: criterion `{}` is not in judge `{}`; agreement is computed per \
                 criterion, so an unknown one has nothing to be compared against",
                a.criterion, judge.id
            ));
            continue;
        };
        match Value::from_json(&a.value, c.scale).and_then(|v| {
            v.check_in(&c.values)?;
            Ok(v)
        }) {
            Ok(v) => typed.push((a.clone(), v)),
            Err(e) => problems.push(format!("line {line}: `{}`: {e}", a.criterion)),
        }
    }

    if !problems.is_empty() {
        for p in problems.iter().take(10) {
            eprintln!("\x1b[31m✗\x1b[0m {}: {p}", opts.path);
        }
        if problems.len() > 10 {
            eprintln!("  … and {} more", problems.len() - 10);
        }
        bail!(
            "{} of {} annotations do not match judge `{}`; nothing was imported",
            problems.len(),
            annotations.items.len(),
            judge.id
        );
    }

    let n = store.insert_annotations(typed).await?;
    let overlap = annotations.overlapping_cells();
    let cells = annotations.cells();

    println!("imported {n} annotations from {}", opts.path);
    println!("  {} raters over {cells} cells", annotations.raters().len());
    println!(
        "  {overlap} cells labelled more than once ({:.0}% overlap)",
        if cells == 0 {
            0.0
        } else {
            100.0 * overlap as f64 / cells as f64
        }
    );
    if overlap == 0 {
        eprintln!(
            "\x1b[33m!\x1b[0m no overlap, so there is no human ceiling. `align` will refuse to \
             report: without knowing how often two people agree with each other, the \
             judge-versus-human number cannot be interpreted."
        );
    }
    Ok(())
}

fn find_criterion<'a>(judge: &'a Judge, id: &str) -> Option<&'a Criterion> {
    judge.criteria.iter().find(|c| c.id == id)
}
