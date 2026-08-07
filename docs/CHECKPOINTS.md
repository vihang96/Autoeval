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
make demo                                   # the default report
make demo ARGS=--confusion                  # per-category breakdown
make demo ARGS="--confusion --stats"        # plus the raw coefficients
```

**What to look at.** The default view is prose, no jargon, five short sections: how often the
judge got it right, whether that is good, whether it is consistent, its blind spot, and how much
to trust the whole thing. The data is hand-built — 40 support tickets, two reviewers, one judge
run three times — and small enough to check yourself.

- **Does each section answer its own heading?** "Is that good?" has to carry the hardest idea in
  the tool: that 90% sounds mediocre until you know two humans only manage 95% on the same
  tickets, so the ceiling is lower than perfect.
- **The blind spot is found, not hardcoded.** The judge never files anything as "other" — all 5
  such tickets go to "billing". Accuracy is 0.875 and barely notices, because billing dominates;
  macro F1 is 0.636 and does. That is the most common way an eval quietly lies.
- **Is anything still too technical?** This is the section most likely to need another pass.
  Candidates: "72 of 80 checks", the confidence range, the word "reviewer" versus "rater".
- **`--stats` is deliberately opt-in.** Nothing in the default view names a coefficient.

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

*Pending. Will let you write a dataset and a judge definition by hand and have `autoeval`
validate and echo them back, so you can judge the file formats before anything depends on them.*
