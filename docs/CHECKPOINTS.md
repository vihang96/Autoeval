# Checkpoints

Every task ends with something you can **run and judge** — not a test count.

The split of expertise on this project is that you own the *experience* and the *product
decisions*, and I own the statistics and the Rust. "30 tests pass" is unfalsifiable from where
you sit: it tells you nothing about whether the thing being built is the right thing. A
checkpoint exists to move as much as possible of the work into territory you can evaluate.

**Format.** Each checkpoint answers five questions:

1. **What this does** — in plain language, no jargon.
2. **Run it** — one command.
3. **What to look at** — the specific decisions worth your judgement.
4. **What I can't validate for you** — where I need your call.
5. **Not done yet** — so the gap is visible rather than implied.

If a checkpoint ever leaves you unable to answer "is this right?", that's a defect in the
checkpoint, not in you. Say so and I'll rebuild it.

---

## Checkpoint 1 — agreement statistics

**What this does.** Given the same items rated by different people — or by the judge more than
once — it measures how much they agree, corrected for the agreement you would get by luck. This
is the foundation everything else stands on: the optimizer later tunes the judge *against* these
numbers, so if they are wrong it confidently makes the judge worse.

**Run it.**

```sh
make demo
```

**What to look at.** Two scenarios print, deliberately unalike, **rendered by the same code**.
The renderer is `autoeval_core::Report` — it knows nothing about any domain; callers hand it
computed facts plus the words for their own field. `align` will build the same type from a real
run, so what you are judging here is the actual report, not a mock-up.

1. **Clinical answer rubric** — 5 responses scored against 4 yes/no criteria, clinician
   coverage deliberately ragged (2 or 3 per response), judge run twice. **Not a
   classification**: many verdicts per sample, no meaningful confusion matrix, and the
   interesting failure is *which criterion* nobody reads the same way.
2. **Support ticket classifier** — 40 items, one label each, two reviewers, judge run three
   times. One verdict per sample, so a confusion matrix and a blind-spot check.

- **Does each section answer its own heading?** "Is that good?" has to carry the hardest idea in
  the tool: that 90% sounds mediocre until you know two humans only manage 95% on the same
  tickets, so the ceiling is lower than perfect.
- **Each row is label · value · basis.** The basis column says what the number is a share of,
  so no figure appears without the thing that makes it mean something. Is that the right
  trade between speed of reading and keeping the facts?
- **The failures are found, not hardcoded, and differ by shape.** The classification case
  surfaces a blind spot — the judge never files anything as "other", and accuracy at 0.875
  barely notices because billing dominates. The rubric case surfaces a *weak criterion*:
  "appropriately cautious in tone" is flagged **← ambiguous wording** because the judge only
  agrees with *itself* 20% of the time on it. That is computable with zero human labels, and
  it is the row that tells a clinician what to rewrite.
- **Nothing is claimed that was not checked.** The rubric report prints no blind-spot line at
  all, because without a confusion matrix that check never ran — saying "none" would imply it
  had.

**What the numbers are.** Five statistics, each reachable for a distinct question rather than
kept for completeness:

| | |
|---|---|
| percent agreement | the layman-facing count, and the headline's own interval |
| Cohen's κ | judge vs human — two *distinct* raters |
| Krippendorff's α | the human ceiling and judge self-agreement — exchangeable raters, and the only one that tolerates a different number of raters per item |
| Gwet's AC1 | prevalence-robust; the default optimizer objective |
| confusion matrix | per-class detail, behind `--confusion` |

Fleiss' κ was implemented and then removed: α subsumes it, and it errors when items carry
different numbers of ratings, which real annotation always does.

**How the numbers are checked.** Every pinned value comes from an independent implementation —
`evalica` for α, `irrCAC` (Gwet's own coefficient family) for AC1 and Cohen's κ.
`scripts/validate_agreement.py` regenerates them, so the tests are not grading their own
homework. Plus property tests for the algebraic invariants: bounds, unanimity, and invariance
under relabeling and rater order.

**Settled so far.** No diagnosis line — it branched into "fix variance" versus "fix the rubric"
as though those were different actions, and both are fixed by editing the judge. Confusion
matrix behind a flag. Judge-vs-ceiling as a percentage with a rationale. Raters shown as
*rater 1, 2, …* from a stable id, so a report can be shared without disclosing who labelled what.

**Still open for you.** Whether the five section headings are the right five. The current
length is deliberate — simplicity here means plain vocabulary, not fewer facts, so the counts
and the sample-size caveat stay.

**Not done yet.** These numbers come from hand-built data in the example file. Nothing reads a
dataset, calls a model, or writes to a database — that is the rest of Milestone 1. ICC, Spearman
and Bland–Altman remain v0.2 (`DESIGN.md` §6).

---

## Checkpoint 2 — core types and loaders

**What this does.** Turns the contracts into code. You write a dataset and a judge by hand;
`autoeval` reads them, refuses the ones that are wrong, and **echoes back what it thinks you
described** — how many units, what the criteria resolve to on your actual samples, and what a
run would cost. No model is called and nothing is spent.

The echo is the point. A file that parses but describes the *wrong evaluation* is the expensive
mistake, and it stays invisible until something prints it back at you.

**Run it.**

```sh
make validate
```

**What to look at.** Two bundled examples, deliberately unalike, through the same loader.

1. **`examples/support/`** — classification. 6 tickets, one label each, three tags, a train/test
   split.
2. **`examples/agent/`** — an agent with tool calls. This one exists to test the contract, not
   to look good: it uses `$ref` to keep a trace out of the JSONL, and `output.steps[*]` to score
   every step of a trajectory whose length differs per task.

- **Does the echo tell you what you meant?** For the agent example: `step_choice 5 targets`
  across three tasks, because they have 1, 4 and 0 steps. `24 verdicts` from `9 judge calls`.
  If those numbers surprise you, the config is wrong and this is where you find out.
- **Read the last line of the agent run.** Task `a-003` has an empty trace, so `step_choice`
  scores nothing on it. That is legal and probably fine — but silence about it would not be.
- **Are the errors usable?** Try breaking a file: duplicate an `id`, misspell `tags` as `tag`,
  point a `$ref` outside the directory. Each fails with `file:line`, what is wrong, and what to
  do instead — never a serde trace. Errors exit 1; notes exit 0.
- **Are the words right?** `unit`, `rater` and `verdict` come from the judge's `[vocabulary]`,
  which is why one example counts "tickets" and the other "tasks".

**Three decisions worth your judgement.**

- **Unknown fields are errors.** `tag` instead of `tags` fails rather than being ignored. Right
  for hand-written files; it does mean a future field breaks old configs.
- **`repeats` lives on the judge, not the run** (`CONTRACTS.md` §7). `repeats = 2` with
  `vote = "majority"` loads but warns, because two runs cannot produce a majority.
- **`prompt` is optional.** Absent means a built-in template, so getting started needs one file
  rather than two. The built-in is also what the optimizer starts from.

**What I can't validate for you.** Whether these are the files you would actually want to write.
The formats are cheap to change now and expensive once runs are stored against them.

**Not done yet.** Nothing calls a model, stores anything, or produces a report — `run`,
`annotate import` and `align` are the rest of Milestone 1. The built-in prompt templates do not
exist yet either: `validate` reports that a judge would use one, but there is nothing to use.
