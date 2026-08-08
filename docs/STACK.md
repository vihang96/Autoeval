# autoeval — dependency stack

Selected from the house dependency set. See [`DESIGN.md`](DESIGN.md) for the design these
choices serve and [`PROVIDERS.md`](PROVIDERS.md) for the provider layer specifically.

Two principles: **take the house crate wherever one exists**, and **feature-gate anything that
would bloat `cargo install autoeval` for someone running it locally**.

## Take

### Runtime and core

```toml
tokio        = { version = "1.53", features = ["fs", "rt-multi-thread", "macros", "io-util", "signal", "test-util"] }
tokio-stream = { version = "0.1", features = ["sync"] }
tokio-util   = "0.7"          # CancellationToken — abort an in-flight run on Ctrl-C
futures      = "0.3"          # buffer_unordered: bounded concurrency over provider calls
async-trait  = "0.1"          # the Provider trait needs dyn-compatible async methods
thiserror    = "2.0"          # library crates
dotenvy      = "0.15"         # API keys
directories  = "6"            # config and cache paths
nanoid       = "0.5"          # run ids, annotator tokens — short and URL-safe for annotation links
strum        = { version = "0.28", features = ["derive"] }
```

`futures::buffer_unordered` is how a run fans out across samples under a concurrency cap;
`tokio-util`'s `CancellationToken` plus `tokio`'s `signal` is how it stops cleanly, which
matters when a run is mid-sweep and holding a half-written transaction.

### Serialization

```toml
serde      = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
toml       = "1.1"    # judge specs
schemars   = "1.2"    # JSON Schema derived from Rust types
base64     = "0.23"   # image attachments
csv        = "1.4"    # annotation export to spreadsheets
sha2       = "0.11"   # dataset and judge identity
```

**`schemars` is the important one.** Structured outputs need a JSON Schema for
`output_config.format`, and deriving it from the Rust verdict type — rather than hand-writing
JSON that must stay in sync with the deserialization target — removes an entire class of
silent drift. Schema and parser come from one definition.

`base64` is required, not optional: it's how document images reach the vision API for the
extraction case.

`csv` earns its place because a 2–5 person team will want annotations in a spreadsheet, and
export is already a design commitment (ground truth is never trapped in the database).

### Build and release tooling

```toml
cargo-husky   = { version = "1.5", default-features = false, features = ["user-hooks"] }
cargo-machete = "0.9"
cocogitto     = "6.1"
vergen-gix    = { version = "9.1", features = ["build", "cargo"] }
```

`cargo-machete` matters more here than usual — this document is an argument for a small
dependency tree, and machete is what keeps it small once contributors start adding things.
Wire it into CI, not just the pre-commit hook.

**`vergen-gix` is load-bearing, not cosmetic.** A measurement tool's outputs need provenance:
every `Report` records the `autoeval` commit and build that produced it. Agreement numbers that
can't be traced to a build are not reproducible, and "the statistics changed and nobody knows
when" is a failure mode worth spending one dependency to prevent.

### Testing

`proptest` for the `agreement` crate, alongside hand-derived fixtures and the external oracles
(`evalica` for α, `irrCAC` for AC1 and Cohen — `scripts/validate_agreement.py`). They catch different things: fixtures verify *specific values*, properties verify
*algebraic invariants* — κ and α bounded by [−1, 1], perfect agreement yielding exactly 1,
invariance under relabeling for nominal data, symmetry across rater order. A transcription error
in a formula usually breaks a property before it breaks a fixture.

### Providers

| Crate | Role |
|---|---|
| `async-openai` | The **OpenAI-compatible impl**. With a custom `api_base` this one crate covers OpenAI, vLLM, LiteLLM proxy, OpenRouter, and Ollama. |
| `gemini-rust` | Optional. Cross-family judging — see self-preference bias in `PROVIDERS.md`. |
| `ollama-rs` | Optional, and **redundant** with `async-openai` (Ollama serves an OpenAI-compatible endpoint). Take it only if native Ollama features are wanted. |

**Anthropic has no crate in the set and no official Rust SDK, so it stays hand-rolled** over
`reqwest`. This is the one provider we own end to end, and it's the one whose features the
design leans on hardest (`output_config.format`, `effort`, `cache_control`, Batches).

### Database

```toml
rusqlite        = { version = "0.38", features = ["bundled", "serde_json"] }
deadpool-sqlite = "0.13"
```

`bundled` statically links SQLite — what the single-binary goal wants. `serde_json` matters
more than it looks: `tags`, criteria, and enum verdict values all round-trip as JSON columns.

`deadpool-sqlite` over `r2d2_sqlite` because `axum` is async. Pick one pool, not both.

**`rusqlite` is pinned to 0.38 by the pool, not by us.** `deadpool-sqlite` 0.13 — the latest —
requires `rusqlite ^0.38`, so although 0.40 exists we cannot take it: two versions of a crate
that links a native SQLite is not a duplicate you want. Re-check this pairing before bumping
either, and confirm with `cargo tree -d` that only pure-Rust duplicates remain.

### HTTP

```toml
axum              = { version = "0.8", features = ["tokio"] }
tower-http        = { version = "0.7", features = ["compression-gzip", "trace"] }
reqwest           = { version = "0.13", default-features = false, features = ["json", "rustls-no-provider"] }
reqwest-middleware = { path = "vendor/reqwest-middleware/reqwest-middleware", features = ["json"] }
reqwest-tracing    = { path = "vendor/reqwest-middleware/reqwest-tracing", features = ["opentelemetry_0_31"] }
```

`reqwest-middleware` + `reqwest-tracing` give the Anthropic impl retry and span instrumentation
for free, which is exactly where we want it — provider calls are the only network I/O and the
only real cost centre.

`tower-http`'s `cors` isn't needed (the UI is same-origin), and `compression-br`/`zstd` are
overkill for localhost.

### Observability

```toml
tracing            = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter", "fmt"] }
indicatif          # + tracing-indicatif, so logs don't smash progress bars
```

Always on. Spans map to the domain: `run` → `sample` → `call`.

The full OpenTelemetry stack — `tracing-opentelemetry`, `opentelemetry`, `opentelemetry-otlp`,
`opentelemetry_sdk`, `opentelemetry-semantic-conventions`, `opentelemetry-appender-tracing`,
`opentelemetry-proto` — goes behind a **default-off `otel` feature**. It's the right stack when
running inside our infra; it's a large tree to impose on someone doing `cargo install autoeval`
to check whether their judge is self-consistent.

**`opentelemetry-semantic-conventions` with `semconv_experimental` is a genuine find here.** The
experimental set includes the **GenAI conventions** — `gen_ai.request.model`,
`gen_ai.usage.input_tokens`, `gen_ai.usage.output_tokens`, and friends. Emit those on the `call`
span and our per-call usage capture (`DESIGN.md` §4.3) is standards-compliant rather than
bespoke, so it lands in any OTel backend already understanding LLM traces. Use these names for
the SQLite columns too — one vocabulary, not two.

`console-subscriber` behind a **dev-only** feature. It needs `RUSTFLAGS="--cfg tokio_unstable"`
and carries runtime overhead; useful if the concurrent run loop ever misbehaves, wrong as a
default.

## Skip

| Block | Why |
|---|---|
| **gRPC / protobuf** (`tonic`, `prost`, and the rest) | No service surface. `autoeval` is a CLI plus a localhost UI. Nothing here applies. |
| **Postgres** (`tokio-postgres`, `deadpool-postgres`, `pgvector`, `tokio-postgres-rustls`) | "Not a hosted service" is a non-goal (`DESIGN.md` §2). Good to know the in-house escape hatch exists if a shared deployment is ever wanted. |
| `sqlite-vec` | No embedding search in v0.1. Plausible later for similar-disagreement retrieval in GEPA few-shot selection or embedding-space active learning — speculative, so not now. Needs `load_extension` on `rusqlite` when it lands. |
| `reqwest-eventsource`, `eventsource-stream` | Streaming buys nothing. A judge returns one short structured verdict; we want it complete, not incremental. |
| `jsonwebtoken` | No auth. 2–5 known people on localhost. |
| `hyper`, `hyper-rustls`, `hyper-util`, `http`, `http-body`, `http-body-util` | Transitive under `axum`/`reqwest`. No direct use. |
| `ratatui` | The annotation experience is a local web UI, decided. Reconsider only if a TUI annotation mode is ever wanted; `indicatif` already covers run progress. |
| `percent-encoding` | Only if UI query-param handling needs it. Not upfront. |
| `rlt` | Load testing. Nothing to load-test — the bottleneck is provider rate limits, not us. |
| `async-dropper`, `async_from` | Explicit shutdown via `CancellationToken` + `tokio::signal` is clearer than async `Drop` for the two things that need flushing (the pool and the OTel exporter). |
| `bincode`, `rmp-serde` | Cached responses store as JSON in SQLite — debuggable with `sqlite3` and `jq`. Revisit `rmp-serde` only if cache size becomes a real problem. |
| `serde_yaml`, `serde-saphyr` | Judges are TOML, datasets are JSONL. No YAML surface. (`serde_yaml` is unmaintained upstream regardless.) |

### `progenitor` — considered for the Anthropic client, rejected

Generating a client from Anthropic's OpenAPI spec is a real alternative to hand-rolling, and
worth stating why we're not doing it. We need **three endpoints** — `/v1/messages`,
`/v1/messages/count_tokens`, and Batches — not a whole API surface. Against that, the request
fields the design depends on most (`output_config.format`, `effort`, `cache_control`, and the
beta-gated ones) are exactly where a generated client is weakest: unions and beta-header-gated
shapes generate awkwardly, and we'd end up hand-patching the generated types anyway. Three
hand-written request structs are less code and more control than a generated crate plus
patches.

### Tokenizers — take, but narrowly

`tiktoken-rs` and `tokenizers` are useful for **pre-flight cost estimation** ("this sweep will
cost roughly $X before you start it") and for checking whether a criteria prefix clears the
512-token prompt-cache minimum before a run silently fails to cache.

⚠️ **`tiktoken-rs` is OpenAI's tokenizer and undercounts Claude tokens by ~15–20%** — more on
code and non-English text. Never use it for Anthropic estimates. Anthropic exposes an exact
`count_tokens` endpoint; use that for Anthropic and `tiktoken-rs` only for OpenAI-family models.
Actual billed usage always comes from the response, never from a local count.

### Also from the set

`rand` 0.9 — bootstrap CIs, and the **only** dependency the `agreement` crate takes, which is
what keeps it independently publishable. `anyhow` 1.0 — CLI binary only; library crates use
`thiserror`.

### Evaluated and rejected: linfa, polars, evalica

Asked whether the statistics and dataset layers should lean on existing crates. Checked rather
than assumed:

| Crate | Finding |
|---|---|
| **linfa** | Its `ConfusionMatrix` has `precision`, `recall`, `accuracy`, `f_score`, `f1_score`, `mcc`, plus ROC/AUC — and **zero agreement statistics** (grep for kappa/Krippendorff/Fleiss/Gwet in `metrics_classification.rs`: 0 hits). So it cannot supply the hard part. It could replace our confusion matrix, but everything returns **`f32`**, and we assert to 1e-12 and bootstrap on top — that is a real precision downgrade for a measurement tool. 33 transitive crates to replace ~150 lines of counting. |
| **polars** | **175 transitive crates — the same as our entire current workspace.** It would roughly double the tree against a 1.5 MB single-binary goal. It also solves a problem we don't have: samples are nested and heterogeneous (attachments, tags, per-sample criteria, arbitrary reference objects), which is document-shaped rather than columnar, and the aggregation polars would do (`GROUP BY` tag) is already SQLite's job on data already in SQLite. Two aggregation engines over one store. |
| **evalica** | A real Krippendorff implementation citing Krippendorff (2018) and the 2006 bootstrapping paper. **Unlinkable from Rust**: `crate-type = ["cdylib"]`, no `rlib`. α only. |
| **irrCAC** (Python) | Gwet's own coefficient family — AC1, Conger's κ, Fleiss, Krippendorff. Python-only, so same story as evalica: an oracle, not a dependency. |

Note the `csv` question was slightly mis-framed: `csv` is for exporting *annotations to
spreadsheets*, not for dataset construction. Datasets are JSONL, parsed with serde.

**Where polars would genuinely earn its place is ingest**, not the core model — reading eval
data users already hold as Parquet or CSV and normalising it into samples. That is a plausible
optional feature later, behind a flag; it is not the data model.

**evalica turned into something better than a dependency.** Because it ships on PyPI, it works
as an out-of-band oracle: `scripts/validate_agreement.py` recomputes α with evalica and checks
it against the values pinned in our tests. All three match exactly, including the
variable-rater-count table. That is the external validation the design originally wanted from
R, at zero cost to the dependency tree, and it keeps `agreement`'s only dependency `rand`.

## Gaps — not in the house set

| Need | Choice |
|---|---|
| Anthropic client | Hand-rolled over `reqwest` (above) |
| CLI parsing | `clap` (derive) |
| Embedding UI assets in the binary | `rust-embed` |
| Migrations | Hand-rolled `user_version` pragma ladder (~40 lines), or `refinery` |
| HTML templating | `maud` or `askama`. Two screens of server-rendered HTML + htmx; `format!` would do, but a compile-checked templating crate is cheap insurance |

Four gaps, three of them trivial. Worth confirming `clap` and `rust-embed` aren't already
standard elsewhere in the house set before adding them.

## Feature layout

```toml
[features]
default = []
otel    = ["tracing-opentelemetry", "opentelemetry", "opentelemetry-otlp", ...]
gemini  = ["gemini-rust"]
ollama  = ["ollama-rs"]
tokio-console = ["console-subscriber"]   # dev only
```

Anthropic and the OpenAI-compatible impl are always compiled — they're the two that make the
tool useful on its own.
