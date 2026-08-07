# autoeval — contracts

The wire formats and type contracts everything else depends on. Settling these first is the
point: they are the expensive things to change once runs and annotations are stored against them.

See [`DESIGN.md`](DESIGN.md) for why, [`USE-CASES.md`](USE-CASES.md) for what they must absorb.

**The rule that shapes all of it** (`DESIGN.md` §2.1): core never interprets domain content.
`input`, `output` and `reference` are opaque JSON; criteria address into them by selector string.
A new domain is a new JSONL file and a new TOML file, never a core change.

Open questions are marked **⟨decide⟩**.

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

⟨decide⟩ Should `tags` values be allowed to be arrays (`"language": ["hi","en"]`)? It makes
multi-label slicing natural and `GROUP BY` harder. Leaning no for v0.1.

---

## 2. Criteria

A criterion is the unit a verdict attaches to. They come from the judge's pool, from the sample
(adaptive rubrics), or both.

```jsonc
{
  "id": "c1",                          // required. unique within its pool.
  "text": "Advises seeking emergency care immediately",   // what the judge is asked
  "target": "output.response",         // what it is asked about. see §3.
  "type": "bool",                      // bool | enum | continuous
  "values": ["correct","wrong","missing","illegible"],    // enum only. closed set.
  "weight": 1.0,                       // optional. aggregation only; default 1.
  "kind": "should_have"                // optional. must_have | must_not_have | should_have
}
```

`weight` and `kind` are **our extension** beyond arXiv:2503.23339 and **default off** — plain
mean unless configured (`USE-CASES.md` §2).

`type` gates which statistics are legal downstream, as a hard error. `continuous` is accepted by
the schema and rejected at report time in v0.1.

---

## 3. Targets — the selector contract

`target` says *what part of the sample* a verdict is about. **Core treats it as an opaque
string.** Only the prompt renderer resolves it, and only for the dotted subset:

| Form | Resolves to |
|---|---|
| `output` | the whole output object |
| `output.response` | a field |
| `output.items[2]` | an array element |
| `reference.invoice_date` | a field of the reference |
| anything else | **passed to the judge verbatim, unresolved** |

That last row is deliberate. `t=[3.2,4.1]` for a robot trajectory span, or `claim:3` for a RAG
claim, mean something to the caller and nothing to us. Keeping `target` a string is what lets
those work without a core change.

**Verdicts are keyed by `(criterion_id, target)`.** One criterion may apply to many targets — the
per-field extraction case — so neither alone is unique.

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

⟨decide⟩ Do we need a `confidence` field on human annotations? It would let uncertain labels be
down-weighted, but it is another thing for a tired annotator to fill in. Leaning no.

---

## 6. Judge configuration — `judge.toml`

### Single judge

```toml
id     = "triage"
model  = "claude-opus-5"
effort = "high"                        # low | medium | high | xhigh | max

mode    = "checklist"                  # checklist | classify
filter  = "all"                        # all | judge | human | sample  (criteria selection)
repeats = 3                            # >1 enables self-agreement
vote    = "majority"                   # majority | unanimous | any — collapses repeats

prompt  = "prompts/triage.md"          # template; {{input}}, {{output}}, {{criteria}}

[vocabulary]                           # what the report calls things
unit = "ticket"; rater = "reviewer"; verdict = "category"

[[criteria]]                           # the pool; omitted when filter = "sample"
id = "category"; target = "output.label"; type = "enum"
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
id = "opus";   model = "claude-opus-5";  effort = "high";   weight = 1.0
[[member]]
id = "gemini"; provider = "gemini";      model = "...";     weight = 1.0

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

⟨decide⟩ Should a panel's members be allowed different `criteria` pools? It would let a cheap
model screen and an expensive one adjudicate. It also means members are no longer comparable to
each other. Leaning no — same criteria for all members.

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

repeats     = 3                        # overrides the judge's own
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

⟨decide⟩ Should `repeats` live on the judge, the run, or both with run winning? Both-with-run-
winning is written above. The argument against: a judge's self-agreement is only comparable
across runs if repeats is fixed to the judge.

---

## What is deliberately not specified

- **Prompt template syntax** beyond `{{input}}` / `{{output}}` / `{{criteria}}`. It will be
  whatever the templating crate gives us; nothing else depends on the details.
- **Continuous values.** Typed in the schema, rejected at report time until v0.2.
- **The optimizer's candidate format.** It reads judge TOML and writes judge TOML; that is
  contract enough until §9 of the design is built.
