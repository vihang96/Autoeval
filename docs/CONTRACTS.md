# autoeval — contracts

The wire formats and type contracts everything else depends on. Settling these first is the
point: they are the expensive things to change once runs and annotations are stored against them.

See [`DESIGN.md`](DESIGN.md) for why, [`USE-CASES.md`](USE-CASES.md) for what they must absorb.

**The rule that shapes all of it** (`DESIGN.md` §2.1): core never interprets domain content.
`input`, `output` and `reference` are opaque JSON; criteria address into them by selector string.
A new domain is a new JSONL file and a new TOML file, never a core change.

Every contract here is settled. Anything still genuinely open is a *feature* deferred to a later
version (`DESIGN.md` §9), not a shape left undecided — the shapes are what runs and annotations
get stored against, so leaving one open is the expensive kind of open.

---

## 1. Eval set — `dataset.jsonl`

One sample per line.

```jsonc
{
  "id": "inv-0412",                    // required. stable, unique. the join key for everything.
  "input":  { "question": "..." },     // opaque. what the system under test received.
  "output": { "response": "..." },     // opaque. what it produced — the thing being judged.
  "reference": { "total": "14500" },   // optional. gold/expected, for reference-based judging.
  "attachments": [                     // optional
    { "kind": "image", "path": "scans/0412.png", "media_type": "image/png" }
  ],
  "tags": { "language": "hi", "acuity": "emergent" },   // optional. string→string. slicing.
  "criteria": [ /* §2 */ ],            // optional. per-sample rubric; absent = use the judge's pool.
  "split": "test"                      // optional. train | val | test. default test.
}
```

| Field | Contract |
|---|---|
| `id` | Required, stable across reruns. Verdicts and annotations join on it, so changing an id orphans history. |
| `input` / `output` / `reference` | **Opaque JSON.** Core stores and hands them to the prompt renderer; it never inspects their structure. This is what keeps the harness case-agnostic. |
| `attachments` | `path` is relative to the dataset file. Loaded and base64-encoded at call time, never stored inline. |
| `tags` | Flat `string → string`. Every report slice comes from here. Flat because nested tags make `GROUP BY` and CLI filters ugly for no gain. |
| `split` | Defaults to `test`, so a user who never thinks about splits cannot accidentally train on their only data. |

**Dataset identity** is the content hash of the file. A run records it, so a report can say
whether it describes the data you are looking at now.

### Agent traces and other large structured outputs

**There is no `trace` field and there will not be one.** An agent trace — messages, tool calls,
tool results, final answer — is what the system produced, so it is `output`, which is already
opaque JSON:

```jsonc
{
  "id": "task-0412",
  "input":  { "task": "Refund the duplicate charge on invoice 4412" },
  "output": {
    "steps": [
      { "thought": "...", "tool": "search_invoices", "args": {"q": "4412"},
        "result": {"ok": true, "hits": 1} },
      { "thought": "...", "tool": "issue_refund", "args": {"id": "4412", "amount": 89.00},
        "result": {"ok": false, "error": "amount exceeds auto-approve limit"} }
    ],
    "answer": "I couldn't complete the refund — it needs manager approval."
  }
}
```

Giving traces a typed field would mean core knows what a tool call is, and the next framework's
trace shape would not fit it. Leaving them in `output` is the whole point of §2.1: criteria
address into the structure by selector (§3), and core never parses it.

Three consequences worth stating, because they are what make agentic evals work here:

- **Per-step judging is target expansion, not a new mode.** `target = "output.steps[*]"` yields
  one verdict per step (§3). Whole-trajectory judging is just `target = "output"`. Both, on the
  same run, is two criteria.
- **Step counts vary by sample**, so verdicts per sample vary too. This is exactly the ragged
  shape Krippendorff's α was kept for (`DESIGN.md` §6) — no extra machinery.
- **Tool outcomes are objective.** "Did `issue_refund` return `ok`?" needs no judge and no
  annotator: it is `source = program` (§4.2), scored by a script. Agentic evals are the case
  where judge-vs-program gives you a real accuracy number at zero annotation cost, and the
  judge is then only asked the parts that genuinely need judgement.

### Out-of-line payloads — `$ref`

Traces run to a few hundred KB, which makes a JSONL dataset awkward to diff and slow to hash. An
object whose **sole** key is `$ref` is replaced by the contents of that file:

```jsonc
{ "id": "task-0412", "input": {...}, "output": { "$ref": "traces/task-0412.json" } }
```

Resolvable anywhere in `input` / `output` / `reference`. This is a transport concern, not domain
interpretation, so it does not breach §2.1 — core still never looks inside what it loaded.

- **Sole key only.** `{"$ref": "x", "note": "y"}` is an error, not a merge. Ambiguity here would
  make a legitimate data key silently change meaning.
- **Relative to the dataset file, and may not escape its directory.** A dataset is a thing you
  are handed by someone else.
- **Not recursive.** A referenced file is data, not another manifest. One level terminates.
- **Dataset identity folds in referenced files** — the hash is the JSONL bytes plus each
  referenced file's bytes, in resolution order. Without this, swapping a trace leaves the hash
  unchanged and a report claims to describe data it does not.

### Tags are flat `string → string`

**No array values.** Not for the `GROUP BY` inconvenience — for report integrity: overlapping
slices mean a sample is counted twice, slice counts no longer sum to `n`, and bootstrap
intervals across slices stop being independent. A layman reading "hi: 40, en: 35, total 60" is
right to be confused.

Multi-valued facts get one of two encodings, both of which slice cleanly: a distinct combined
category (`"language": "hi+en"` — usually the slice you actually wanted), or one tag per member
(`"lang_hi": "true"`).

**No declared tag schema either.** The risk a schema would guard against is a typo silently
splitting one group into two, and the slice table already exposes that: a stray `"hi "` shows up
as its own row with `n = 3` next to `hi` with `n = 400`. Self-revealing beats a second file to
keep in sync.

---

## 2. Criteria

A criterion is the unit a verdict attaches to. They come from the judge's pool, from the sample
(adaptive rubrics), or both.

```jsonc
{
  "id": "c1",                          // required. unique within its pool.
  "text": "Advises seeking emergency care immediately",   // what the judge is asked
  "target": "output.response",         // what it is asked about. see §3.
  "type": "bool",                      // bool | enum | ordinal | continuous
  "values": ["correct","wrong","missing","illegible"],    // enum/ordinal. closed set, ordered.
  "weight": 1.0,                       // optional. aggregation only; default 1.
  "kind": "should_have"                // optional. must_have | must_not_have | should_have
}
```

`weight` and `kind` are **our extension** beyond arXiv:2503.23339 and **default off** — plain
mean unless configured (`USE-CASES.md` §2).

### `type` — what it stores, and what it gates

`type` does two jobs: it says what `Value` variant the verdict holds, and it gates which
statistics are legal downstream, as a hard error rather than a coercion.

| `type` | Stored as | Agreement treatment | Status |
|---|---|---|---|
| `bool` | `Value::Bool(bool)` | nominal, two categories | v0.1 |
| `enum` | `Value::Enum(String)` | nominal — every disagreement counts the same | v0.1 |
| `ordinal` | `Value::Enum(String)` | distance-weighted — near misses count less | **v0.2** |
| `continuous` | `Value::Continuous(f64)` | interval / ICC | **v0.2** |

**A Likert scale is `ordinal`, not `continuous`.** The distinction is not pedantry, it is the
difference between a right and a wrong agreement number. A 1–5 scale scored as `enum` treats a
4-vs-5 disagreement as exactly as bad as 1-vs-5, which understates agreement badly and makes a
judge that is consistently one notch high look random. Scored as `continuous` it claims the gap
between 1 and 2 equals the gap between 4 and 5, which is the assumption Likert scales are least
able to support.

**Ordinal needs no new storage.** The score is a category — the *order* is a property of the
criterion (position in `values`), not of the verdict, so it lives in the judge config where it
is stated once instead of on every stored row where it could drift. This is why `ordinal` can be
deferred without being a migration: write Likert data today as `enum` with `values` already in
scale order, and turning on the ordinal statistic later re-reads the same rows.

Mechanically the v0.2 work is small and already scaffolded: α is computed from a coincidence
matrix, and nominal / ordinal / interval differ only in the difference function δ applied to a
pair of categories — 0-or-1 for nominal, rank distance for ordinal, squared difference for
interval. One function, three arms.

**But prefer not to need it.** `USE-CASES.md` §2 exists because arXiv:2503.23339 found that
decomposing Likert criteria into many precise boolean ones raised expert agreement from ≈0.60 to
≈0.80 — the gain came from granularity of the *questions*, not from the scale. None of the five
supported cases is a holistic 1–5 judge, and that is a stance, not an omission. `ordinal` is the
escape hatch for a scale you have already committed to, not the recommended shape for a new one.

`continuous` is for genuinely real-valued measurements that no decomposition helps — kernel
latency, trajectory error (`USE-CASES.md` §§4–5). It reports differently too: no confusion
matrix, no categories, no percent agreement. That is the actual reason it waits for v0.2.

---

## 3. Targets — the selector contract

`target` says *what part of the sample* a verdict is about. **Core treats it as an opaque
string.** Only the prompt renderer resolves it, and only for the dotted subset:

| Form | Resolves to |
|---|---|
| `output` | the whole output object |
| `output.response` | a field |
| `output.items[2]` | an array element |
| `output.steps[*]` | **every** element — expands to one target per element (below) |
| `reference.invoice_date` | a field of the reference |
| anything else | **passed to the judge verbatim, unresolved** |

That last row is deliberate. `t=[3.2,4.1]` for a robot trajectory span, or `claim:3` for a RAG
claim, mean something to the caller and nothing to us. Keeping `target` a string is what lets
those work without a core change.

**Verdicts are keyed by `(criterion_id, target)`.** One criterion may apply to many targets — the
per-field extraction case — so neither alone is unique.

### Expansion — `[*]`

`[*]` is the one selector form whose target set is **not known from the judge config alone**; it
is resolved per sample. A criterion with `target = "output.steps[*]"` against a four-step trace
becomes four asked-for targets, `output.steps[0]` … `output.steps[3]`, and the §4 completeness
rule applies to the expanded set: four verdicts, no more, no fewer.

Only expanded targets are ever stored, so nothing downstream knows expansion happened — the
verdict key stays `(criterion_id, target)` and stays unique.

It earns its place by being general rather than agentic: one criterion per trace step, per
extracted line item, per retrieved claim, per trajectory segment. Without it those cases can
only be expressed by enumerating targets in each sample's own `criteria` block, which works but
makes the dataset author write out what the data already says.

Expansion is **only** defined for the dotted-path subset. `[*]` inside an unresolvable selector
is passed through verbatim like any other unknown form, not silently ignored.

---

## 4. Judge output contract

What a judge call must produce. This schema is derived from the Rust type via `schemars` and
sent as `output_config.format`, so the schema and the parser cannot drift.

```jsonc
{
  "verdicts": [
    {
      "criterion": "c1",
      "target": "output.response",
      "value": true,                   // type must match the criterion's declared type
      "rationale": "The response opens by telling the user to call emergency services."
    }
  ]
}
```

Rules, all enforced as errors rather than repaired:

- **Exactly one verdict per `(criterion, target)` asked for.** Missing → error. Extra → error.
  Duplicates → error. A judge that silently skips criteria produces a report with a hole in it.
- **`value` must match the declared type.** `"yes"` for a `bool` is a failure, not a coercion.
- **`rationale` is required and non-empty.** It is what humans adjudicate against and what GEPA
  consumes as reflective signal (`DESIGN.md` §1.1). A bare score is unusable by feature 3.

A call does not always yield verdicts, so the stored outcome is a three-way envelope:

```rust
enum Outcome {
    Verdicts { verdicts: Vec<Verdict>, usage: Usage },
    Refused  { category: Option<String>, usage: Usage },  // stop_reason: "refusal"
    Failed   { error: String, attempts: u32 },
}
```

`Refused` is a first-class outcome, not a parse failure — expected on clinical content
(`USE-CASES.md` §2). Reports state refusals separately; they are neither agreement nor
disagreement.

---

## 5. Human rater contract

### Annotations — `annotations.jsonl`

**Deliberately the same shape as a judge verdict**, because that is what makes them comparable
without a translation layer.

```jsonc
{
  "sample_id": "inv-0412",
  "rater_id": "u_7f3a",                // stable. reports show "rater 1" (DESIGN.md §4)
  "criterion": "c1",
  "target": "output.response",
  "value": "correct",
  "rationale": "",                     // optional for humans, required for judges
  "elapsed_ms": 8400,                  // required. the adaptivity claim is a time claim.
  "labeled_at": "2026-08-07T10:12:03Z",
  "round": "round-1"                   // optional. groups a labelling session.
}
```

### Rater registry — `raters.jsonl`

```jsonc
{
  "id": "u_7f3a",
  "group": "expert",                   // expert | non_expert | <custom>. an analysis dimension.
  "languages": ["hi", "en"],           // capability routing (USE-CASES.md §1)
  "domains": ["cardiology"]
}
```

`group` is not just routing: between-group agreement is a reported result, and it is how you
find things like non-experts agreeing with each other more than experts do.

### Overlap

A round declares `overlap` — the fraction of samples deliberately given to more than one rater.
**Without overlap there is no ceiling and every other number is uninterpretable, so `align`
refuses to report** (`DESIGN.md` §8, invariant 3). Default 0.25.

### No `confidence` field

Down-weighting uncertain labels would raise the measured human ceiling by deleting the thing the
ceiling exists to measure. Low human-human agreement caused by genuinely ambiguous items **is
the finding** — it is what tells you the criterion needs rewriting rather than the judge. Filter
it out and the report says the rubric is fine.

It would also make numbers non-comparable across annotators, since self-reported confidence is
calibrated differently by every person reporting it.

Where an item truly cannot be rated, that is a **category** (`"unclear"`, `"illegible"`) in the
criterion's `values` — the same move extraction already makes. A category stays in the data,
appears in the confusion matrix, and can be counted; a weight quietly vanishes.

---

## 6. Judge configuration — `judge.toml`

### Single judge

```toml
id     = "triage"
model  = "claude-opus-5"
effort = "high"                        # low | medium | high | xhigh | max

mode    = "checklist"                  # checklist | classify
filter  = "all"                        # all | judge | human | sample  (criteria selection)
repeats = 3                            # >1 enables self-agreement. judge-level on purpose (§7)
vote    = "majority"                   # majority | unanimous | any — collapses repeats

prompt  = "prompts/triage.md"          # template; {{input}}, {{output}}, {{criteria}}

[vocabulary]                           # what the report calls things
unit    = "ticket"
rater   = "reviewer"
verdict = "category"

[[criteria]]                           # the pool; omitted when filter = "sample"
id     = "queue"
text   = "Which queue should this ticket be routed to?"
target = "output.label"
type   = "enum"
values = ["billing", "technical", "other"]

[aggregate]                            # how criteria collapse to a score
method = "mean"                        # mean | weighted_sum
gates  = "none"                        # none | must_not_have_zeroes
```

### Panel — multiple judges

Same file, `[[member]]` instead of a single model. Deferred to v0.2, but the shape is fixed now
so stored verdicts do not need migrating.

```toml
id   = "triage-panel"
mode = "checklist"

[[member]]
id     = "opus"
model  = "claude-opus-5"
effort = "high"
weight = 1.0

[[member]]
id       = "gemini"
provider = "gemini"
model    = "..."
weight   = 1.0

[panel]
aggregate = "majority"                 # majority | unanimous | any | weighted
tie_break = "abstain"                  # abstain | first | error
```

Panel contract:

- Each member is evaluated independently and **every member verdict is stored**, not just the
  aggregate. Panel disagreement is a signal about the criteria, and discarding it would throw
  away the most interesting data in the run.
- Aggregation produces one verdict per `(criterion, target)`, `source = judge`, with the panel's
  id. It happens **in Rust**, never by asking a model to reconcile (`DESIGN.md` §8, invariant 5).
- `abstain` on a tie records no verdict rather than guessing; that sample is excluded from
  agreement with a counted reason.

**All members share one criteria pool.** The case for per-member pools is a cheap model
screening and an expensive one adjudicating — but that is a *cascade*, not a panel. It has
different aggregation (sequential, conditional) and different economics, and folding it into
`[[member]]` would produce a panel whose members cannot be compared, which makes member
disagreement — the most interesting data in the run — undefined rather than merely unmeasured.

If cascades are wanted they arrive as their own mechanism, not as a relaxation of this one.

---

## 7. Eval configurables

What a run takes, in precedence order: CLI flag → run file → judge file → default.

```toml
[run]
dataset     = "data/support.jsonl"
judge       = "judges/triage.toml"
split       = "test"                   # which split to evaluate
tags        = { channel = "email" }    # filter to a slice
limit       = 0                        # 0 = all; otherwise first N after filtering

concurrency = 8                        # simultaneous provider calls
cache       = "read-write"             # read-write | read-only | bypass
budget_calls = 500                     # hard ceiling; the run stops and reports spend

[report]
by = ["language", "acuity"]            # tag keys to slice the report by
```

| Configurable | Why it exists |
|---|---|
| `split` | Invariant 6. The optimizer must not see `test`. |
| `tags` / `limit` | Iterate on a slice without re-running everything. |
| `concurrency` | Provider rate limits are the binding constraint, not our throughput. |
| `cache` | `read-only` reproduces a past run exactly; `bypass` forces fresh calls. Note the cache key includes the repeat index (invariant 1). |
| `budget_calls` | Cost is candidates × samples × repeats. A run that quietly costs $200 is a bug. |

### `repeats` belongs to the judge

**`repeats` is part of the judge's definition, not a run knob**, and it is deliberately absent
from `[run]` above.

The reason is `vote`. Together the two decide what a single judge verdict *is*: `repeats = 2`
with `vote = "majority"` is a different judge from `repeats = 3` with `vote = "majority"`,
because at two there is no majority to take and a disagreement has to fall back to the first
run. A run file that overrides `repeats` therefore silently changes the judge's collapse
semantics while the judge file still claims otherwise — and it does so in a file that gets
committed and copied between projects, where nobody reads it again.

It also breaks comparison. Self-agreement is the stability ceiling every other number is read
against; estimating it from two repeats and from five gives intervals of very different width,
so a run-level override makes two reports look comparable when they are not.

The judge's content hash covers `repeats` and `vote`, so a change to either is a different judge
to the optimizer rather than a confusingly better-scoring version of the same one.

**Iterating cheaply is still supported**, through `--repeats` on the command line: recorded on
the run and **surfaced in the report as a deviation** from the judge's declared value. The
distinction being drawn is not judge-versus-run, it is *visible and transient* versus *invisible
and persistent*.

---

## What is deliberately not specified

- **Prompt template syntax** beyond `{{input}}` / `{{output}}` / `{{criteria}}`. It will be
  whatever the templating crate gives us; nothing else depends on the details.
- **Continuous values.** Typed in the schema, rejected at report time until v0.2.
- **The optimizer's candidate format.** It reads judge TOML and writes judge TOML; that is
  contract enough until §9 of the design is built.
