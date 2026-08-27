//! `autoeval run` — evaluate a judge over a dataset.
//!
//! The cache is consulted **before** any provider, keyed on everything that could change the
//! answer *including the repeat index*. That is what makes a re-run free and offline, and it is
//! also the invariant a variance run depends on: without the repeat in the key, three repeats
//! would be one call served three times and the judge would look perfectly stable.

use anyhow::{Context, bail};
use autoeval_core::criteria::Criterion;
use autoeval_core::{Dataset, Judge, Sample, Split, prompt, target};
use autoeval_provider::{Anthropic, Asked, JudgeRequest, Offline, Outcome, Provider, Synthetic};
use autoeval_store::{CallUsage, NewRun, Store, StoredVerdict};
use futures::StreamExt;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum CacheMode {
    /// Read hits, record misses. The default.
    ReadWrite,
    /// Read hits, never call out. Reproduces a past run exactly.
    ReadOnly,
    /// Ignore the cache entirely and call for everything.
    Bypass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Backend {
    /// Refuses every call; the run is served entirely from cache.
    Offline,
    Anthropic,
    /// A deterministic pseudo-judge. Fixtures only — its verdicts mean nothing.
    Synthetic,
}

pub struct Options {
    pub judge: String,
    pub dataset: Option<String>,
    pub db: String,
    pub backend: Backend,
    pub cache: CacheMode,
    pub concurrency: usize,
    pub limit: usize,
    pub split: Option<Split>,
    /// Overrides the judge's own `repeats`. **Recorded and reported as a deviation**
    /// (`CONTRACTS.md` §7) — the file stays the source of truth.
    pub repeats: Option<u32>,
}

/// One provider call: a sample, at a repeat index.
struct Unit {
    sample_idx: usize,
    repeat: u32,
    request: JudgeRequest,
}

pub async fn run(opts: Options) -> anyhow::Result<()> {
    let judge = Judge::load(&opts.judge)?;
    for w in judge.warnings() {
        eprintln!("\x1b[33m!\x1b[0m {w}");
    }

    let dataset_path = opts
        .dataset
        .clone()
        .context("--dataset is required (a judge does not name its data)")?;
    let dataset = Dataset::load(&dataset_path)?;

    let repeats = opts.repeats.unwrap_or(judge.repeats).max(1);
    if let Some(n) = opts.repeats {
        eprintln!(
            "\x1b[33m!\x1b[0m repeats overridden to {n}; the judge declares {}. Recorded on \
             this run as a deviation.",
            judge.repeats
        );
    }

    let split = opts.split.unwrap_or(Split::Test);
    let chosen: Vec<&Sample> = dataset
        .samples
        .iter()
        .filter(|s| s.split == split)
        .take(if opts.limit == 0 {
            usize::MAX
        } else {
            opts.limit
        })
        .collect();
    if chosen.is_empty() {
        bail!("no samples in split `{split}` of {dataset_path}");
    }

    let prompt_template = load_template(&judge)?;
    let units = plan(&judge, &chosen, repeats, prompt_template.as_deref())?;

    let store = Store::open(&opts.db)
        .await
        .with_context(|| format!("opening {}", opts.db))?;
    let run_id = store
        .start_run(NewRun {
            judge_id: judge.id.clone(),
            judge_identity: judge.identity.clone(),
            dataset_path: dataset_path.clone(),
            dataset_identity: dataset.identity.clone(),
            split: split.to_string(),
            model: judge.model.clone(),
            repeats,
            vote: judge.vote.to_string(),
        })
        .await?;

    let backend: Arc<dyn Provider> = match opts.backend {
        Backend::Offline => Arc::new(Offline),
        Backend::Anthropic => Arc::new(Anthropic::from_env().map_err(|e| anyhow::anyhow!(e))?),
        Backend::Synthetic => {
            eprintln!(
                "\x1b[33m!\x1b[0m using the synthetic judge: verdicts are deterministic \
                 fixtures and carry no meaning about the model named in the judge file"
            );
            Arc::new(Synthetic)
        }
    };

    let unit_word = if chosen.len() == 1 {
        judge.vocabulary.unit.clone()
    } else {
        format!("{}s", judge.vocabulary.unit)
    };
    println!(
        "run {run_id}  {} {unit_word} × {repeats} repeats = {} calls  via {}",
        chosen.len(),
        units.len(),
        backend.name()
    );

    let store = Arc::new(store);
    let results = futures::stream::iter(units.into_iter().map(|unit| {
        let (store, backend, cache) = (store.clone(), backend.clone(), opts.cache);
        let sample_id = chosen[unit.sample_idx].id.clone();
        async move {
            let outcome = serve(&store, backend.as_ref(), &unit.request, cache).await;
            (sample_id, unit, outcome)
        }
    }))
    .buffer_unordered(opts.concurrency.max(1))
    .collect::<Vec<_>>()
    .await;

    let mut failures = Vec::new();
    let mut refusals = 0usize;

    for (sample_id, unit, (outcome, from_cache)) in results {
        let usage = outcome.usage();
        store
            .insert_usage(
                &run_id,
                &sample_id,
                unit.repeat,
                &judge.model,
                CallUsage {
                    input_tokens: usage.input_tokens,
                    output_tokens: usage.output_tokens,
                    cache_read_tokens: usage.cache_read_input_tokens,
                    cache_write_tokens: usage.cache_creation_input_tokens,
                    served_from_cache: from_cache,
                },
            )
            .await?;

        match outcome {
            Outcome::Verdicts { verdicts, .. } => {
                let rows = verdicts
                    .into_iter()
                    .map(|v| StoredVerdict {
                        sample_id: sample_id.clone(),
                        verdict: v,
                    })
                    .collect();
                store.insert_verdicts(&run_id, rows).await?;
            }
            Outcome::Refused { .. } => refusals += 1,
            Outcome::Failed { error, .. } => {
                failures.push(format!("{sample_id} repeat {}: {error}", unit.repeat))
            }
        }
    }

    let status = if failures.is_empty() {
        "complete"
    } else {
        "partial"
    };
    store.finish_run(&run_id, status).await?;

    report(&store, &run_id, refusals, &failures).await?;
    if !failures.is_empty() {
        bail!(
            "{} of the calls failed; nothing was invented to fill the gaps",
            failures.len()
        );
    }
    Ok(())
}

/// Cache first, provider second. Returns the outcome and whether it came from the cache.
async fn serve(
    store: &Store,
    backend: &dyn Provider,
    req: &JudgeRequest,
    mode: CacheMode,
) -> (Outcome, bool) {
    let key = req.cache_key();

    if mode != CacheMode::Bypass
        && let Ok(Some(body)) = store.cache_get(&key).await
    {
        match serde_json::from_str::<Outcome>(&body) {
            Ok(o) => return (o, true),
            // A cache entry we can no longer read is a miss, not a crash: the format moved on.
            Err(e) => tracing::warn!(%key, %e, "discarding unreadable cache entry"),
        }
    }

    if mode == CacheMode::ReadOnly {
        return (
            Outcome::failed(format!(
                "cache miss for sample `{}` repeat {} and --cache read-only forbids calling out",
                req.sample_id, req.repeat
            )),
            false,
        );
    }

    let outcome = backend.judge(req).await;
    if mode == CacheMode::ReadWrite
        && outcome.is_cacheable()
        && let Ok(body) = serde_json::to_string(&outcome)
    {
        let _ = store.cache_put(&key, &req.model, &body).await;
    }
    (outcome, false)
}

/// Expand every criterion over every chosen sample into concrete calls.
///
/// Done up front, before anything is spent, so a selector that cannot expand fails the run
/// rather than emerging halfway through as a partial result.
fn plan(
    judge: &Judge,
    samples: &[&Sample],
    repeats: u32,
    template: Option<&str>,
) -> anyhow::Result<Vec<Unit>> {
    let mut units = Vec::new();
    for (sample_idx, sample) in samples.iter().enumerate() {
        let pool: &[Criterion] = sample.criteria.as_deref().unwrap_or(&judge.criteria);
        let mut asked_pairs: Vec<(&Criterion, String)> = Vec::new();
        for c in pool {
            for t in target::expand(&c.target, sample)
                .map_err(|e| anyhow::anyhow!("sample `{}`: {e}", sample.id))?
            {
                asked_pairs.push((c, t));
            }
        }
        if asked_pairs.is_empty() {
            continue; // Nothing to ask; `validate` already warns about this shape.
        }

        let instructions = prompt::render(judge, sample, &asked_pairs, template);
        let asked: Vec<Asked> = asked_pairs
            .iter()
            .map(|(c, t)| Asked {
                criterion: c.id.clone(),
                target: t.clone(),
                text: c.text.clone(),
                scale: c.scale,
                values: c.values.clone(),
            })
            .collect();

        for repeat in 0..repeats {
            units.push(Unit {
                sample_idx,
                repeat,
                request: JudgeRequest {
                    model: judge.model.clone(),
                    effort: judge.effort,
                    instructions: instructions.clone(),
                    asked: asked.clone(),
                    sample_id: sample.id.clone(),
                    repeat,
                },
            });
        }
    }
    Ok(units)
}

fn load_template(judge: &Judge) -> anyhow::Result<Option<String>> {
    let Some(p) = &judge.prompt else {
        return Ok(None);
    };
    let dir = judge.path.parent().unwrap_or(std::path::Path::new("."));
    Ok(Some(std::fs::read_to_string(dir.join(p)).with_context(
        || format!("reading prompt {}", p.display()),
    )?))
}

async fn report(
    store: &Store,
    run_id: &str,
    refusals: usize,
    failures: &[String],
) -> anyhow::Result<()> {
    let t = store.usage_totals(run_id).await?;
    let stored = store.verdicts_for_run(run_id).await?.len();
    println!("  {stored} verdicts stored");
    println!(
        "  {} calls, {} served from cache",
        t.calls, t.served_from_cache
    );
    if t.input_tokens + t.output_tokens > 0 {
        println!(
            "  {} input + {} output tokens ({} read from prompt cache)",
            t.input_tokens, t.output_tokens, t.cache_read_tokens
        );
    }
    if refusals > 0 {
        println!("  {refusals} refused — counted separately, neither agreement nor disagreement");
    }
    for f in failures.iter().take(5) {
        eprintln!("\x1b[31m✗\x1b[0m {f}");
    }
    if failures.len() > 5 {
        eprintln!("  … and {} more", failures.len() - 5);
    }
    Ok(())
}
