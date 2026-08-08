//! `autoeval` — an evaluation harness built on LLM-as-judge.
//!
//! Command surface follows `docs/DESIGN.md` §9.

mod align;
mod annotate;
mod run;
mod validate;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "autoeval", version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check a dataset and/or judge file, and echo back what they describe.
    Validate {
        #[arg(long)]
        dataset: Option<String>,
        #[arg(long)]
        judge: Option<String>,
    },
    /// Run a judge over a dataset.
    Run {
        /// Path to the judge TOML.
        judge: String,
        #[arg(long)]
        dataset: Option<String>,
        #[arg(long, default_value = "autoeval.db")]
        db: String,
        /// `offline` serves entirely from the cache and never calls out.
        #[arg(long, value_enum, default_value_t = run::Backend::Offline)]
        provider: run::Backend,
        #[arg(long, value_enum, default_value_t = run::CacheMode::ReadWrite)]
        cache: run::CacheMode,
        #[arg(long, default_value_t = 8)]
        concurrency: usize,
        /// 0 means every sample in the split.
        #[arg(long, default_value_t = 0)]
        limit: usize,
        #[arg(long)]
        split: Option<autoeval_core::Split>,
        /// Override the judge's `repeats`. Recorded and reported as a deviation.
        #[arg(long)]
        repeats: Option<u32>,
    },
    /// Characterize judge variance. Needs no human labels.
    Variance {
        #[arg(long)]
        judge: String,
        #[arg(long, default_value_t = 5)]
        repeats: u32,
    },
    /// Import human labels, or open the annotation UI.
    Annotate {
        #[command(subcommand)]
        action: AnnotateAction,
    },
    /// Report agreement between two sources.
    Align {
        #[arg(long)]
        judge: String,
        #[arg(long, default_value = "autoeval.db")]
        db: String,
        /// Slice the report by a tag key.
        #[arg(long)]
        by: Option<String>,
    },
    /// Rubric drafting and review.
    Rubric {
        #[command(subcommand)]
        action: RubricAction,
    },
}

#[derive(Subcommand)]
enum AnnotateAction {
    /// Import annotations from a JSONL file.
    Import {
        /// Path to annotations.jsonl.
        path: String,
        #[arg(long)]
        judge: String,
        /// Optional raters.jsonl, so groups appear in the report.
        #[arg(long)]
        raters: Option<String>,
        #[arg(long, default_value = "autoeval.db")]
        db: String,
    },
    /// Open the annotation UI.
    Open,
}

#[derive(Subcommand)]
enum RubricAction {
    /// Generate draft criteria for a dataset.
    Gen {
        #[arg(long)]
        dataset: String,
    },
    /// Review and approve drafts.
    Review {
        #[arg(long)]
        open: bool,
    },
    /// Export approved rubrics to JSONL.
    Export,
}

fn init_tracing() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "autoeval=info".into()),
        )
        .init();
}

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        // Print only the top-level message. Loader errors already read `path:line: what went
        // wrong`, and anyhow's "Caused by:" chain would restate the same sentence twice.
        eprintln!("\x1b[31merror\x1b[0m {e}");
        std::process::exit(1);
    }
}

async fn run() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    init_tracing();

    use RubricAction::{Export, Gen, Review};
    match Cli::parse().command {
        Command::Validate { dataset, judge } => validate::run(dataset, judge)?,
        Command::Run {
            judge,
            dataset,
            db,
            provider,
            cache,
            concurrency,
            limit,
            split,
            repeats,
        } => {
            run::run(run::Options {
                judge,
                dataset,
                db,
                backend: provider,
                cache,
                concurrency,
                limit,
                split,
                repeats,
            })
            .await?
        }
        Command::Variance { judge, repeats } => {
            tracing::info!(judge, repeats, "variance: not implemented yet")
        }
        Command::Annotate {
            action:
                AnnotateAction::Import {
                    path,
                    judge,
                    raters,
                    db,
                },
        } => {
            annotate::import(annotate::Options {
                path,
                judge,
                raters,
                db,
            })
            .await?
        }
        Command::Annotate {
            action: AnnotateAction::Open,
        } => {
            tracing::info!("annotate open: the UI is not built yet; use `annotate import`")
        }
        Command::Align { judge, db, by } => align::align(align::Options { judge, db, by }).await?,
        Command::Rubric {
            action: Gen { dataset },
        } => tracing::info!(dataset, "rubric gen: not implemented yet"),
        Command::Rubric {
            action: Review { open },
        } => tracing::info!(open, "rubric review: not implemented yet"),
        Command::Rubric { action: Export } => {
            tracing::info!("rubric export: not implemented yet")
        }
    }
    Ok(())
}
