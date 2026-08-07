//! `autoeval` — an evaluation harness built on LLM-as-judge.
//!
//! Command surface follows `docs/DESIGN.md` §9.

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "autoeval", version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run a judge over a dataset.
    Run {
        /// Path to the judge TOML.
        judge: String,
        #[arg(long)]
        dataset: Option<String>,
    },
    /// Characterize judge variance. Needs no human labels.
    Variance {
        #[arg(long)]
        judge: String,
        #[arg(long, default_value_t = 5)]
        repeats: u32,
    },
    /// Open the annotation UI.
    Annotate {
        #[arg(long)]
        open: bool,
    },
    /// Report agreement between two sources.
    Align {
        #[arg(long)]
        judge: String,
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

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "autoeval=info".into()),
        )
        .init();

    let cli = Cli::parse();
    match cli.command {
        Command::Run { judge, dataset } => {
            tracing::info!(judge, ?dataset, "run: not implemented yet");
        }
        Command::Variance { judge, repeats } => {
            tracing::info!(judge, repeats, "variance: not implemented yet");
        }
        Command::Annotate { open } => {
            tracing::info!(open, "annotate: not implemented yet");
        }
        Command::Align { judge, by } => {
            tracing::info!(judge, ?by, "align: not implemented yet");
        }
        Command::Rubric { action } => match action {
            RubricAction::Gen { dataset } => {
                tracing::info!(dataset, "rubric gen: not implemented yet")
            }
            RubricAction::Review { open } => {
                tracing::info!(open, "rubric review: not implemented yet")
            }
            RubricAction::Export => tracing::info!("rubric export: not implemented yet"),
        },
    }
    Ok(())
}
