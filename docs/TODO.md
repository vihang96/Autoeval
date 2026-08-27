# autoeval — what is next

**A handoff note, not a backlog.** It exists so this project can be picked up cold without
re-deciding things that were already decided, and without re-discovering the traps.

Read [`DESIGN.md`](DESIGN.md) for why the tool is shaped this way and
[`CONTRACTS.md`](CONTRACTS.md) for the wire formats. Everything in CONTRACTS.md is **settled** —
if something there looks wrong, that is a change to argue for, not an open question to fill in.

---

## Where it stands

Milestone 1 is done: `run → annotate import → align` works end to end, offline, with no API key.
21 commits, 152 tests, `make check` green on 1.97.1 and on the declared MSRV of 1.94.

```sh
make demo      # the report, from fixture data
make validate  # check the bundled datasets and judges; echo back what they describe
make eval      # the full loop
make check     # fmt + clippy -D warnings + tests
```

Built: `agreement` (five statistics, oracle-validated), `core` (samples, criteria, judges,
selectors, prompts, report), `store` (SQLite), `provider` (Anthropic, offline, synthetic), and
the `validate` / `run` / `annotate import` / `align` commands.

Not built: the `server` crate is still a stub — no annotation UI, no rubric UI.

---

## Next, in order

### 1. One live Anthropic call — *the only real unknown in the codebase*

`crates/provider/src/anthropic.rs` is written and its **response** handling is tested against
recorded payloads. Its **request** shape has never been sent to the real API, because there was
no key in the environment where it was written. The shape came from the `claude-api` skill
reference, notably that `effort` lives inside `output_config` and not at the top level.

```sh
export ANTHROPIC_API_KEY=...
cargo run -p autoeval-cli -- run examples/support/judge.toml \
  --dataset examples/support/dataset.jsonl --provider anthropic --limit 1 --repeats 1
```

Do this before trusting any number that came from a real model. It is cheap and it is the
difference between "written" and "working".

### 2. `align --by <tag>`

Prints a warning and reports unsliced today. `Dataset::tag_values()` already groups the keys;
what is missing is carrying sample tags into the report and rendering one block per slice.

**Watch out:** slices must partition. That is why tags are flat `string → string`
(`CONTRACTS.md` §1) — overlapping slices double-count samples, slice counts stop summing to `n`,
and bootstrap intervals across slices stop being independent.

### 3. `variance` — the adoption wedge

Repeat sampling and prompt perturbation, reported without a single human label. Sequenced before
the annotation UI on purpose (`DESIGN.md` §9): it is the one command that delivers value with no
labelling effort, so it is what gets someone to try the tool.

Everything it needs exists — `repeats` in the cache key, per-criterion self-agreement, the
report renderer. It is mostly a new assembly over stored verdicts.

### 4. Extraction, through unmodified core

The §2.1 generality test: a second use case that differs from classification on every axis must
work with a new JSONL file and a new TOML file, **touching no Rust**. If it needs a core change,
the abstraction is not holding and that is worth knowing before more is built on it.

Needs `attachments` actually loaded and base64-encoded at call time (declared in the contract,
not yet implemented) and vision capability checks.

### 5. Annotation UI (`server` crate)

axum + `maud` + `rust-embed`, server-rendered HTML with htmx — **not a JS SPA**. Two screens that
show content, take a click, and submit. A JS build pipeline inside a Rust workspace is where this
class of project stalls (`DESIGN.md` §9).

`annotate import` already covers the path this replaces, so the UI improves a working flow rather
than unblocking a broken one. It is also the biggest schedule risk here.

### 6. Then: relevance filter (`filter = "judge"` / `"human"`), rubric gen/review

`Filter::is_supported_in_v0_1` already returns `false` for these and `validate` warns.

---

## v0.2, deliberately deferred

| Item | Why it waits |
|---|---|
| GEPA optimizer | Built last on purpose: it maximizes whatever number it is given, so an unvalidated measurement layer yields a confidently wrong judge. Everything it needs landed in v0.1. |
| Ordinal / distance-weighted agreement | Typed and gated off. **No storage change needed** — ordering belongs to the criterion, not the row, so existing data is re-read rather than migrated. The work is one difference function with three arms over the coincidence matrix α already builds. |
| Continuous statistics | Reports differently — no categories, no confusion matrix, no percent agreement. That, not the arithmetic, is why it waits. |
| Judge panels | Shape is fixed in `CONTRACTS.md` §6 so stored verdicts will not need migrating. `[[member]]` currently fails with an explanation rather than an unknown-field error. |
| Pairwise mode, multi-label, ICC / Spearman / Bland–Altman | No supported case needs them. |

---

## Decisions from the last session that live nowhere else

Contract decisions are in `CONTRACTS.md`; dependency decisions are in `STACK.md`. These are the
implementation calls that would otherwise be re-litigated, each with the reason that makes it
non-obvious.

- **Caching lives in `run`, not in any provider.** A hit then costs nothing at all rather than
  the cheapest possible call, providers stay thin translators, and replay needs no provider
  behind it. See `crates/provider/src/lib.rs`.
- **Failures are never cached.** A transient 500 recorded as the answer would make every later
  run faithfully reproduce an outage.
- **`Judge.effort` is `Option`, and absent means the backend chooses.** It used to default to
  `High`, which both made a cost decision on the user's behalf and broke the capability check —
  a judge explicitly asking for `high` on a backend without effort support passed silently,
  because the check compared against the default.
- **The synthetic provider reads the material** (picks whichever declared value the text mentions
  most, ties left unsettled, plus a fixed dissent rate). The first version answered from a hash
  and every report showed a hopeless judge — which exercises the plumbing and nothing else,
  because a bug making a *good* judge look bad would be invisible against that background.
  **Its verdicts mean nothing about any real model.**
- **Verdicts are returned in the order they were asked for**, not the order they came back, so
  two repeats of one request are comparable row by row.
- **Stored values are `(kind, text, num)` columns, not a JSON blob**, so agreement queries can
  group by category in SQL instead of deserializing every row to find out what it says.
- **Timestamps are epoch milliseconds.** Sortable without parsing, unambiguous about zone, and no
  date dependency for a tool that never does calendar arithmetic. The exception is
  `annotations.labeled_at`, stored verbatim because it is the annotator's, not ours.
- **A report carries a confusion matrix or per-criterion detail, not usually both** — the two
  answer the same question for the two different sample shapes.
- **`reqwest` needs a rustls provider feature.** It was declared `rustls-no-provider` with
  nothing installing one, so `Client::new()` panicked on construction.
- **`rusqlite` is capped at 0.38 by `deadpool-sqlite`,** not by preference. Details in
  `STACK.md`; re-check with `cargo tree -d` before bumping either.

## Traps worth not re-learning

- **The repeat index must stay in the cache key and in the verdicts primary key.** Without it,
  three repeats are one entry served three times, every repeat agrees by construction, and the
  report announces a perfectly stable judge. Silent, and it invalidates the number the tool is
  built on. Tests in `provider/src/lib.rs` and `store/src/lib.rs` fail if it is dropped.
- **`Value::is_supported_in_v0_1` is not sufficient as the v0.1 gate.** An ordinal score is
  stored as `Enum`, so it passes. Gate on the criterion's declared `type`.
- **Statistics are hand-written because crates.io has no inter-rater library.** Every pinned
  value is cross-checked against `evalica` and `irrCAC` via `scripts/validate_agreement.py`. Run
  it after touching `agreement`; do not add a metric that cannot be validated this way.
- **`Fleiss' κ` generalizes Scott's π, not Cohen's κ.** They coincide only under matched
  marginals. It was implemented, found redundant with α, and removed.
- **Two floating-point rewrites were rejected for moving pinned digits:** building α's
  coincidence matrix from category counts, and `f1 = 2tp/(2tp+fp+fn)`. Both are algebraically
  equal to what is there and not bit-equal.
- **`make demo` output is byte-comparable** and has been used as a refactoring check. Keep it
  that way.
