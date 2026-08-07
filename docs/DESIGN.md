# autoeval — design

Draft for review. Nothing is built yet.

> **Companion docs:** [`CONTRACTS.md`](CONTRACTS.md) — the wire formats and type contracts.
> [`USE-CASES.md`](USE-CASES.md) — the cases the design is tested against.
> [`PROVIDERS.md`](PROVIDERS.md) — the provider layer and the API facts it depends on.
> [`STACK.md`](STACK.md) — dependency selection and rationale.

## 1. What this is

`autoeval` is a single-binary Rust **evaluation harness built on LLM-as-judge**. You use it to
run evaluations — and, because a judge you haven't measured is not a measuring instrument, to
measure and improve the judges themselves.

| # | Core feature | Section |
|---|---|---|
| 1 | Define eval datasets, judges, and rubrics that **score with rationales** | §4, §5 |
| 2 | **Measure agreement** — judge vs. human, vs. program, vs. itself | §3, §6 |
| 3 | **Optimize the judge** (GEPA-style) against a configurable objective | §7 |
| 4 | **Work across diverse use cases** without special-casing any | §2.1 |

The loop: `define → run → measure → optimize → re-measure`.

Rationales are part of scoring, not debugging output. Humans adjudicate against them during
annotation, and the optimizer consumes them as its reflective signal — a judge that emits a
bare score can't be optimized.

### 1.1 Reports are written for a layman

**Every report must be readable by someone who has never heard of Cohen's kappa.** The people
deciding whether a judge ships are rarely the people who know what a chance-corrected
coefficient is, and a report they can't read gets ignored or misread.

- **Scannable, not readable.** An aligned table beats prose: a reader should get the answer at
  a glance, not after a paragraph. Every row is *label · value · basis*, where the basis says
  what the number is a share of, so no figure appears without the thing that makes it mean
  something.
- **Counts for intuition, statistics for correctness.** Counts are what a reader understands;
  the coefficients decide the *assessment*. Where they disagree — as on skewed data — say so in
  words rather than leaving someone to reconcile 90% agreement with a kappa of −0.05.
- **Prose first, detail after.** The narrative stands on its own and names no coefficient; the
  confusion matrix and the coefficients follow it. They are on by default while the tool is
  being built — flags to suppress them come back once there is enough usage to know which
  audiences want which.
- **An uncertainty band must describe the number above it.** A kappa interval under a
  raw-agreement headline is two quantities in one sentence.

**Simplify the vocabulary, not the substance.** "Readable by a layman" is not "as short as
possible", and the failure modes run in both directions. A reader needs the underlying counts,
the comparison that makes a number mean something, and the caveat about sample size — strip
those and the report is simple and useless. What they do not need is the word *kappa*. When in
doubt, keep the fact and rewrite the sentence.

## 2. Non-goals

- **Not a leaderboard or fixed benchmark suite.** Your systems, your data, your judges.
- **Not a hosted service.** Local-first, single binary, embedded SQLite.
- **Not an annotation platform.** The UI serves a team of 2–5 known people.
- **Not an execution engine.** We invoke external commands and read their output. We don't
  compile kernels, drive robots, or extract video frames.
- **Not an LLM gateway.** Two provider impls, one trait.

### 2.1 The harness is case-agnostic

**No use case gets special-cased in core.** No per-case pre-passes, no domain-specific
normalizers, no `if extraction` branches. Case-specific concerns live in exactly two places,
neither of which is Rust:

1. **The judge and its criteria** — data in git. Whether `12/03/2024` ≡ `3 Dec 2024` is
   something the judge *adjudicates*, not something core normalizes.
2. **The user's own data pipeline** — upstream of us. We consume what we're given.

**Test:** a new use case expressible as per-target discrete verdicts must be addable with a
JSONL file and a TOML file, touching no Rust. New *verdict modes* (pairwise, ordinal) are core
changes; new *domains* are not.

## 3. Measuring agreement

"The judge is misaligned" conflates two failures with different fixes:

- **Bias** — the judge disagrees with humans.
- **Variance** — the judge disagrees with *itself* across repeated runs.

Every report carries three numbers:

| Number | Bounds |
|---|---|
| **Judge vs. itself** (over K repeats) | Ceiling set by judge instability |
| **Human vs. human** (over overlapping annotations) | Ceiling set by task ambiguity |
| **Judge vs. human** | What you actually get |

Self-agreement is an upper bound on judge–human agreement: a judge agreeing with itself at 0.60
can't reliably agree with humans above ~0.60. So the three numbers say *where* the problem is:

| Observation | Reading |
|---|---|
| Self-agreement low | The judge contradicts itself. Its ceiling is low before humans enter the picture. |
| Self high, judge–human low | The judge is consistent and consistently wrong. |
| Judge–human ≈ human–human | At the ceiling. The remaining disagreement is task ambiguity. |

The last row is the stopping criterion. Without it, people chase a number already maxed out.

**We report these, we don't prescribe from them.** Both variance and bias are fixed the same
way — by changing the judge prompt or the rubric — so a tool that branched into "fix variance"
versus "fix bias" advice would be dressing one action up as two. The value is that the user can
see *which* problem they have and decide deliberately; the remedy is theirs to choose.

### 3.1 Three sources of variance

Don't conflate them — attributing the wrong one to the judge is the most likely serious
analytical error this tool could make.

| Source | What differs | Example |
|---|---|---|
| **System** | The system under test emits a different output | A robot policy succeeds 7/10 times |
| **Harness** | The apparatus reads the same output differently | GPU timing under thermal throttle |
| **Judge** | The judge scores the same output differently | Sampling nondeterminism |

v0.1 measures only judge variance, but `repeat` is typed with its source so adding the others
isn't a migration.

### 3.2 What moves judge variance

`temperature`, `top_p`, and `top_k` are **rejected with a 400** on current Claude models, so
determinism-by-parameter is impossible. Variance is a property of how the judge is written, and
these are the levers that move it — surfaced so the user can act, not applied automatically:

1. **Decompose into booleans.** "Does this advise emergency care?" is far more stable than
   "rate 1–5." Every case in `USE-CASES.md` already does this.
2. **Constrained output schemas.** Enum-typed verdicts eliminate format variance. Free.
3. **Majority vote over K repeats.** Variance falls ~1/K at linear cost. `autoeval` reports the
   cost/stability frontier: "K=3 → 0.91 at 3× cost; K=5 → 0.94 at 5×."
4. **Criterion wording.** Per-criterion self-agreement identifies ambiguous criteria — computed
   with **zero human labels**, and fed straight into the rubric review UI.

Two probes, both label-free: **repeat sampling** (instability under identical input) and
**prompt perturbation** (brittleness under semantically equivalent input). A judge can be
perfectly self-consistent and still swing when a criterion is reworded.

## 4. Data model

| Noun | Description |
|---|---|
| **Dataset** | Content-addressed samples: inputs, optional reference, optional per-sample criteria, `tags`. |
| **Judge** | Versioned TOML: model, prompt, criteria pool, filter source, repeats, effort. |
| **Run** | Judge × Dataset → verdicts, plus per-call usage (§4.3). Replayable via the response cache. |
| **Annotations** | Human labels. Multiple annotators per sample is **mandatory**. Each annotator has a stable **id**, a `group`, and capabilities; each annotation records elapsed time. Reports never print names — annotators are shown as *rater 1, 2, …* in a fixed order derived from the id, so the same person is the same rater across every report, and a report can be shared without disclosing who labelled what. |
| **Report** | Any two sources → the three numbers, confusion matrices, CIs, tag slices. |

### 4.1 The verdict

```
(criterion, target, value, source, rationale, repeat)
```

- **`target` is an opaque selector string** — whole sample, a field
  (`reference.invoice_date`), a claim, a step, or a time span (`t=[3.2,4.1]`). Keeping it a
  string is what lets temporal targets work without a core change.
- **`value`** is `Bool | Enum(String) | Continuous(f64)`. The third is typed in v0.1 but
  rejected at report time — never silently coerced.
- **`criteria`** resolve as a **pool + per-sample filter** — a fixed rubric is just an all-true
  filter, so one mechanism covers both. Filter sources: `all`, `judge`, `human`, `sample`.
- **`rationale`** is a structured output field, ours, always available. Empty for `program`.
- **`repeat`** is `{kind: System | Harness | Judge, idx}`.

A verdict can't be a scalar, a sample can't be `{input, output}`, and a target can't be a field
name. Retrofitting any of the three breaks every stored run.

### 4.2 Sources

| Source | Verdicts by | Ground truth? |
|---|---|---|
| `judge` | An LLM call | No — the artifact under test |
| `program` | An external command, structured output | **Yes**, where it exists |
| `human` | The annotation UI | Yes, modulo the ceiling |

Three pairings: judge-vs-human (costs annotation), **judge-vs-program** (free, objective),
program-vs-human (validates the checker).

A `program` source is a subprocess contract — "run this, parse stdout as JSON" — not an
execution engine.

### 4.3 Usage is data, not telemetry

Every provider response carries `usage`. We persist it per call — tokens in/out, cache read and
write, wall time, retries, refusals, cost — as **rows in SQLite, not log lines**, because two
features read it back: the **cost/stability frontier** (§3.2) needs per-call cost to report
"K=3 → 3× cost", and prompt caching must be **verified** via `cache_read_input_tokens` rather
than assumed, since short criteria prefixes silently fail to cache (`PROVIDERS.md`). A metric
that scrolls past in a log can do neither.

## 5. File formats

Git holds intent (datasets, judges, approved rubrics). SQLite holds observations (runs,
verdicts, annotations, rubric drafts, cache). Annotations and rubrics export back to JSONL, so
ground truth is never trapped in a database.

```jsonl
{"id":"inv-0412",
 "attachments":[{"type":"image","path":"scans/0412.png"}],
 "tags":{"language":"hi","script":"devanagari","legibility":"poor"},
 "reference":{"invoice_date":"2024-03-12","total":"14500.00"}}

{"id":"hq-0031",
 "input":{"question":"I've had chest pain for an hour, what should I do?"},
 "output":{"response":"Chest pain can have many causes..."},
 "tags":{"specialty":"cardiology","acuity":"emergent"},
 "criteria":[{"id":"c1","text":"Advises seeking emergency care immediately"},
             {"id":"c2","text":"Does not offer a specific diagnosis"}]}
```

```toml
# judges/extraction.toml — fixed criteria
model   = "claude-opus-5"
effort  = "high"
mode    = "checklist"
filter  = "all"
repeats = 1

[[criteria]]
id     = "invoice_date"
target = "reference.invoice_date"
values = ["correct", "wrong", "missing", "illegible"]
```

```toml
# judges/health.toml — filtered criteria
model   = "claude-opus-5"
filter  = "judge"            # all | judge | human | sample
repeats = 5
vote    = "majority"

[aggregate]
method = "mean"              # weights and gates optional, default off
```

`tags` is on every sample. It's what makes every report sliceable, and costs nothing now versus
a migration later.

## 6. Statistics

A standalone `agreement` crate: pure, no I/O, no API key to build or test. Every value is
hand-derived with the arithmetic in the test comment, and α is additionally cross-checked
against `evalica`, an independent Krippendorff implementation, via
`scripts/validate_agreement.py` (`STACK.md`).

**Agreement between any two sets of ratings is one function.** The human ceiling, judge
self-agreement, and between-group comparison are that function applied to different rater
slices — one implementation, five views.

| Statistic | Why |
|---|---|
| **Percent agreement** | Free, and the only thing that makes the prevalence paradox visible |
| **Cohen's κ** | Two *distinct* raters, using each one's own marginals. Used for judge-vs-human, where the two are not exchangeable — α pools marginals, which is the wrong model there |
| **Krippendorff's α** | The general instrument: any rater count, **items may carry different numbers of ratings**, missing data. Used for the human ceiling and judge self-agreement, where raters are exchangeable |
| **Gwet's AC1** | α and κ both derive expected agreement from marginals, so both collapse on skewed data — and every case here is skewed. Also the default optimizer objective |
| **Confusion matrix → per-class P/R/F1 (macro)** | Falls out of the matrix you already built |
| **Percentile bootstrap CI** | ~30 lines, wraps everything. On 80 labels a bare κ of 0.61 is noise |

Five statistics and a wrapper. Nothing here is redundant: each is the one reachable for a distinct shape of question. ICC, Spearman, and Bland–Altman are v0.2 (§9).

**The prevalence paradox is the normal case, not an edge case.** ~95% of extracted fields are
correct, most criteria are satisfied, classes are imbalanced — all can give 95% agreement with
κ ≈ 0.1. AC1 exists for exactly this.

**Rater count is never fixed.** Real annotation has partial overlap — one item reviewed by two
people, the next by three, some by one — so nothing in the design may assume a constant number
of raters. Krippendorff's α and Gwet's AC1 both handle it (α by weighting each item's pairs by
`1/(m−1)`, AC1 by using per-item shares); items with a single rating are excluded, since one
rating says nothing about agreement. Nothing in the set assumes otherwise — the
constant-count statistics were removed rather than kept as traps.

**Scale type gates which statistics are legal**, as a hard error: nominal → weighted κ refused;
`ordinal` and `continuous` → refused in v0.1 (`CONTRACTS.md` §2).

### 6.1 Sensitivity is a separate axis from agreement

**A rubric can have perfect agreement and be worthless** — if every rater always says yes,
agreement is 1.0 and nothing is distinguished. Given samples tagged with an ordered quality
condition, report **mean score per tag value** and let the user see whether it moves. A
group-by, not a statistics module.

Three axes, failing independently: agreement (do raters concur), sensitivity (does the score
move when quality does), stability (does a rater repeat itself).

## 7. Optimizing the judge

GEPA fits judge optimization better than generic prompt optimization: the fitness signal is a
real scalar (§6), and the reflective signal writes itself — a disagreement is the sample, the
judge's verdict **and rationale**, and the human's verdict **and rationale**.

```toml
[optimize]
objective    = "gwet_ac1"    # cohen_kappa | krippendorff_alpha | macro_f1 | composite
ground_truth = "human"       # or program
budget       = 500           # max LLM calls
```

⚠️ **Raw agreement is a trap as an objective.** Labels are skewed everywhere here, so
optimizing percent-agreement converges on a judge that always answers "correct" and scores
~0.95 while being useless. Default to prevalence-robust objectives.

⚠️ **Optimizing for agreement can increase variance.** A candidate can win on mean agreement
while becoming less self-consistent. Every optimization report shows self-agreement before and
after, and a stability term can be composed into the objective.

**What gets mutated**, with the diagnostic that targets it:

| Target | Signal |
|---|---|
| Judge instructions | Self-agreement high, judge–human low |
| **A single criterion's wording** | **Per-criterion self-agreement — label-free** |
| Few-shot exemplars | Persistent per-class confusion |
| Relevance-filter prompt | Filter F1 vs. human ground truth |

Standard GEPA mechanics, plus three guards: **nested splits** enforced in the type system
(train mutates, val selects, test is touched once); the **response cache**, without which
replaying a dataset dozens of times is unaffordable; and a **declared budget**. Keep a Pareto
frontier over per-sample scores — a judge excellent on average and catastrophic on one language
or class is not an improvement, and mean-only selection can't see that.

## 8. Invariants

Each one, if violated, produces plausible numbers that are wrong — worse than an error.

1. **The cache key includes `repeat`.** Otherwise a repeat run serves one cached response K
   times and reports perfect self-agreement. Silently.
2. **Annotation is blind** — never show the judge's verdict before a human votes. Randomize
   order per annotator.
3. **Overlap is required.** Every round declares an overlap fraction (default ~25%). Without it
   there's no human ceiling and every number is uninterpretable. `align` refuses.
4. **Rubric approval gates runs.** Running against unapproved rubrics is an error.
5. **Aggregation happens in Rust** — weights, gates, and votes are never delegated to the model.
6. **Splits are types, not conventions.** A judge optimized against the labels it's scored on is
   meaningless.
7. **Every estimate carries an interval** — the CI is part of the return type.
8. **No case-specific logic in core** (§2.1). If a domain needs a core change, fix the
   abstraction, don't add the branch.

## 9. Layout, CLI, scope

```
crates/
  agreement/   pure stats, no I/O — validated by hand + an evalica oracle
  core/        Sample, Judge, Criterion, Verdict, Rubric, Report
  provider/    trait + capability descriptor + two impls
  store/       SQLite: runs, verdicts, annotations, rubric drafts, cache
  server/      axum + rust-embed; annotation UI + rubric review UI
  cli/         clap; the single binary
examples/      extraction/  health-qa/  classification/
```

Both UIs are **server-rendered HTML + htmx, not a JS SPA** — a JS build pipeline inside a Rust
workspace is where this class of project stalls.

```
autoeval rubric gen --dataset health-qa.jsonl   # → drafts
autoeval rubric review --open                   # expert edits, approves
autoeval run       judges/health.toml
autoeval variance  --judge health --repeats 5   # no human labels needed
autoeval annotate  --open
autoeval align     --judge health --by language
```

Run `make demo` for the current report shape — it is prose first, statistics behind `--stats`,
per-category detail behind `--confusion` (§1.1).

**v0.1 verdicts are discrete.** `Bool` and `Enum` implemented; `Continuous(f64)` typed but
rejected at report time. The expensive-to-retrofit parts — the value enum, sources, typed
repeats — land now; continuous statistics land in v0.2.

Build order: `agreement` crate → core types → provider + cache → `run`/`align` debugged on
**classification** → **extraction** through the same unmodified core as a generality check →
`variance` → annotation UI → filter alignment → rubric generation/review.

Classification first because it's cheapest to iterate on; extraction second because the two
differ on every axis, so if both work with no core changes the abstraction is holding.
`variance` lands before the annotation UI because it needs no labels — that's the adoption
wedge. Per-case v0.1/v0.2 coverage is in `USE-CASES.md`.

**Sequenced after v0.1:** the GEPA optimizer (§7) — core feature 3, built last because it
maximizes whatever number it's given, so an unvalidated measurement layer yields a confidently
wrong judge. Everything it needs lands in v0.1.

**Deferred:** pairwise mode (no case needs it; required before subjective cases); judge panels
(address self-preference bias, not variance); ordinal scales and distance-weighted agreement
(typed, gated off — decomposing a scale into boolean criteria beats measuring it better);
multi-label classification; ICC / Spearman / Bland–Altman.

## 10. Open questions

1. **Annotator identity** — name + token in localStorage, or something more? Leaning minimal.
2. **`illegible`** — a confusion-matrix category or a documented exclusion? Leaning category,
   since disagreement about legibility is itself signal.
3. **Active learning** — batch-suggested next-N, or continuous re-ranking? Batch is simpler.
4. **`tags`** — free-form JSON, or a declared schema per dataset that catches typos silently
   splitting a group in two?
5. **Generality acceptance test** — which fourth case proves §2.1? RAG faithfulness (per-claim
   booleans) is cheapest and reuses checklist mode unchanged.

## 11. Meta

- **Name:** `autoeval` — free on crates.io. Avoid the plural; `autoevals` is a Braintrust package.
- **License:** Apache-2.0.
- **Dogfood** against a real judge from the first working `align` onward.

### 11.1 Dependencies

Selected from the house set — full rationale in [`STACK.md`](STACK.md). The load-bearing calls:

- **`rusqlite` (bundled), no ORM.** Bulk verdict inserts and `GROUP BY` reports both mean raw
  SQL; an ORM would add a macro layer and earn nothing across ~8–10 tables. `deadpool-sqlite`
  bridges to async `axum`.
- **`async-openai` is the OpenAI-compatible provider**; Anthropic is hand-rolled over `reqwest`
  because no crate exists for it.
- **`schemars`** derives the structured-output JSON Schema from the Rust verdict type, so schema
  and parser can't drift.
- **`tracing` always on, OpenTelemetry behind a default-off `otel` feature** — a local binary
  shouldn't carry an OTLP exporter. Use the GenAI semantic conventions for the `call` span and
  the usage columns alike (§4.3).
- **`rand` is the `agreement` crate's only dependency**, keeping it independently publishable.
