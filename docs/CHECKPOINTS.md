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

**What this does.** Given the same items rated by different people (or by the judge more than
once), it measures how much they agree — corrected for the agreement you'd expect by luck. This
is the foundation everything else stands on: the optimizer later tunes the judge *against* these
numbers, so if they're wrong it confidently makes the judge worse.

**Run it.**

```sh
make demo
```

**What to look at.**

The output is the shape `autoeval align` will print for real. The data is hand-built — 40
support tickets, two human annotators, one judge run three times — and small enough that you can
check it yourself. Four things are worth your judgement:

- **Is the three-number layout readable?** Judge-vs-itself, human-vs-human, judge-vs-human. The
  claim is that one agreement number is useless without the two ceilings, because you can't tell
  a bad judge from a genuinely ambiguous task. Does that land when you look at it?
- **Does the ceiling percentage explain itself?** "86%" with four lines of rationale beneath it.
  The point is that 0.778 sounds mediocre until you know no judge could beat 0.901 on this data.
- **`--confusion` shows a real failure.** Accuracy is 0.875, which looks fine. Macro F1 is 0.636.
  The gap is that the judge **never predicts "other"** — it calls those tickets billing, and
  since billing dominates, accuracy barely notices. This is the single most common way an eval
  lies to you. Is the way it's surfaced clear enough?
- **The last section shows why there's more than one statistic.** Same data, 90% of labels
  matching, and Cohen's kappa reads −0.053 while Gwet's AC1 reads 0.890. Both are "correct". If
  a report showed you only kappa there, you'd bin a judge that was working.

**Settled so far.** The diagnosis line is gone — it branched into "fix variance" vs "fix the
rubric" as if those were different actions, and they aren't: both are fixed by changing the
judge prompt or rubric. The tool measures variance so the user can decide deliberately; it
doesn't prescribe. The confusion matrix moved behind `--confusion`, since it earns its space on
classification and mostly clutters elsewhere. Judge-vs-ceiling is now a percentage with a
rationale rather than a bare ratio.

**Still open for you.** Are three numbers plus intervals the right density for a default view,
or is that already too much? And should the interval be shown inline as `[0.65–0.96]`, or only
when it's wide enough to matter?

**How the numbers are checked.** Every statistic is pinned to a value produced by an
independent implementation — `evalica` for Krippendorff's α, `irrCAC` (Gwet's own coefficient
family) for AC1 and Cohen's κ. `scripts/validate_agreement.py` regenerates them. So the tests
are not grading their own homework.

**Not done yet.** These numbers come from hand-built data in the example file. Nothing reads a
dataset, calls a model, or writes to a database — that's the rest of Milestone 1. ICC, Spearman and
Bland–Altman remain v0.2 (`DESIGN.md` §6).

---

## Checkpoint 2 — core types and loaders

*Pending. Will let you write a dataset and a judge definition by hand and have `autoeval`
validate and echo them back, so you can judge the file formats before anything depends on them.*
