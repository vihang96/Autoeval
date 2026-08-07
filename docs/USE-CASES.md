# autoeval — use cases

The cases the design is tested against. They exist to **pressure-test the general design**
([`DESIGN.md`](DESIGN.md) §2.1), not to be individually accommodated. The first three are
anchors; the last two are deliberately hostile.

| Case | Verdict per | Value | What it forces |
|---|---|---|---|
| Doc extraction (handwritten, multilingual) | Field | Enum | Image inputs; `illegible` as a real value; language-matched annotators; tag-sliced reports |
| Health QA (adaptive precise boolean rubrics) | Criterion | Bool | Criteria pool + per-sample filter; aggregation in code; rater groups; annotation time |
| Text classification (single-label multi-class) | Sample | Enum | Confusion matrix primary; weighted κ refused |
| GPU kernel design | Layer | Bool + continuous | Non-LLM verdict sources; continuous values |
| Robot policy evaluation | Criterion, time span | Bool | `target` as a selector string; system variance |

**None is a holistic 1–5 Likert judge.** All are per-target discrete verdicts aggregated in
code. That convergence is what lets v0.1 defer ordinal scales, weighted κ, pairwise mode, and
panels.

| Case | v0.1 | v0.2 |
|---|---|---|
| Extraction | Per-field enums | — |
| Health QA | Per-criterion booleans, filter alignment | ICC, aggregate-score Spearman |
| Classification | Everything | — |
| GPU kernels | Correctness + design quality | Performance |
| Robot policy | Checklist verdicts | Continuous trajectory metrics |

---

## 1. Document extraction — handwritten, multilingual

**The input is an image.** Vision attachments in the sample schema. Degraded scans benefit more
from giving the judge crop/zoom tools than from raising thinking budget.

**Ground truth is itself uncertain.** Annotators disagree about *what the document says*, not
just whether the extraction was right. So: `illegible` is a first-class verdict value, not a
missing one; annotators get a free-text "what I believe it says" field; and the human ceiling
varies by legibility, which makes a global agreement number meaningless.

**Multilingual adds two constraints.** Annotators must be language-matched — an English-only
labeler can't adjudicate Devanagari — so annotator capabilities and routing are needed from day
one. And much of what the judge adjudicates is **normalization equivalence**: is `12/03/2024` ≡
`3 Dec 2024`? Is a transliterated name a match? Is reversed given/family name ordering correct?
Most disagreement lives here.

Per `DESIGN.md` §2.1 that normalization is **judge work, not core work**. A judge that can adjudicate it is
demonstrating the flexibility we want to measure; engineering the question away in core would
remove both the flexibility and the ability to measure it.

Both constraints force the same feature: **tag-sliced reports**. One number hides that the
judge is fine on Latin script and failing on Devanagari.

## 2. Health QA — adaptive precise boolean rubrics

Modelled on Mallinar et al., *A Scalable Framework for Evaluating Health Language Models*
(arXiv:2503.23339).

### The mechanism, precisely

Three rubric types, each a transformation of the last:

| Type | Construction |
|---|---|
| **Likert** | Baseline. A few complex criteria on a 1–5 scale. |
| **Precise Boolean** | Each Likert criterion decomposed into many granular yes/no criteria — roughly an order of magnitude more. |
| **Adaptive Precise Boolean** | The pool filtered per (query, response) pair to the criteria that are actually relevant. |

Three points the name makes easy to misread:

1. **"Adaptive" is criterion *selection*, not per-sample authoring.** A fixed global **pool**
   plus a **per-sample filter**. Criteria are never written fresh per question. A fixed rubric
   is just an all-true filter, so one mechanism covers both.
2. **The filter has two sources, one of which is ground truth for the other.** An LLM
   zero-shot relevance classifier (*auto-adaptive*) validated against three medical experts
   with majority vote (*human-adaptive*): ~77% accuracy, ~83% F1 overall, but with wide spread
   (glucose ≈91 F1; total sleep and RHR/HRV ≈67, near chance). The paper prefers **recall over
   precision** — dropping an important criterion is worse than keeping an irrelevant one.
3. **"Precise" means granular, not weighted.** No weights, no must-have/must-not-have gating;
   aggregation is a plain mean, with Likert normalized to [0,1] by dividing by 5 for
   comparison. Weights and gates in `DESIGN.md` §5 are our extension and **default off**.

**The filter is itself a set of boolean verdicts**, so auto-vs-human filter agreement is
judge-vs-human agreement computed by machinery we already have. No new code path.

### What this case demands of the design

- **ICC on boolean data** is the paper's headline statistic, justified because a *fixed* rater
  panel scores every target. Reported: Likert ≈0.60 (expert) / 0.75 (non-expert); Precise
  Boolean ≈0.73 / 0.88; Auto-Adaptive ≈0.75 / 0.88. Krippendorff's α covers the same case and
  also handles missing data, so ICC ships in v0.2 for numerical comparability, not correctness.
- **Rater groups as an analysis dimension**, not just routing — expert / non-expert / auto,
  compared pairwise. This surfaces the counterintuitive result: **non-experts agreed with each
  other substantially more than experts did**. Invisible without group slicing.
- **Annotation time as a measured outcome.** Filtering halved it: ~7.5→2.7 min for experts,
  ~14→5 min for non-experts. The central claim of adaptivity is a time claim, so a tool that
  doesn't record time can't substantiate it.
- **Sensitivity as an axis separate from agreement.** Feeding progressively richer inputs
  (query → +biomarkers/wearables → +context) should move scores if the rubric discriminates.
  Likert hit a ceiling; boolean rubrics tracked. See `DESIGN.md` §6.1.
- **Aggregate in Rust, never in the model.** The judge emits one boolean per criterion; our
  code computes the mean. Asking the model for a total is less reliable and unauditable.
- **Two levels of agreement.** Per-criterion, and on the aggregated score. The per-criterion
  level is more diagnostic — it says *which* criterion is misaligned, not just *that* something
  is.
- **Error asymmetry.** A false negative on "advises emergency care" is not comparable to one on
  "mentions hydration."
- **Expensive annotators.** Disagreement-based active learning is load-bearing here. Prefer
  high overlap on a small subset over thin coverage of many.
- Expect `stop_reason: "refusal"` on clinical content — a recorded outcome, never a parse
  failure.

One methodological detail worth reproducing: the paper binarized Likert scores (5→1 else 0;
then 4–5→1 else 0) to check the comparison was fair, and **both binarizations scored worse than
either original Likert or Precise Boolean**. The gain comes from granularity of the *questions*,
not binarization of the *answers*. In `autoeval` that's two judges over one dataset.

### Rubric lifecycle — our extension

The paper used a fixed expert-authored pool. We generate drafts, experts edit, then approve.
The edit trail is the generator's eval dataset, free:

| Metric | Meaning |
|---|---|
| Acceptance rate | Survived review unchanged |
| Edit rate | Kept but reworded |
| Deletion rate | Model-invented, expert-rejected → generator **precision** |
| **Addition rate** | Expert-written, model-missed → generator **recall** |

Addition rate matters most: if a model generates the rubric *and* judges against it, you can
score high agreement on a checklist that omits what actually matters. Note the symmetry with
the filter's recall-over-precision preference — in both cases wrongly dropping a criterion is
worse than wrongly keeping one, and that asymmetry should be configurable.

## 3. Text classification — single-label multi-class

Two readings, both supported by identical math:

- **Guideline adherence** — no gold label; the judge decides whether the classifier's label is
  defensible under written guidelines.
- **Annotator replacement** — the classifier *is* the judge, and we measure whether it can
  stand in for human labelers. "Can this model replace my annotation team, and at what measured
  cost in agreement?"

Design-wise this is the **nominal** case: confusion matrix primary, unweighted κ, per-class
P/R/F1 with macro averaging under imbalance. **Weighted κ is refused as an error** — meaningless
on unordered categories.

Also the cheap, high-N case: tight bootstrap intervals, affordable slicing. Useful contrast to
health QA, where N is small and expensive — which is why **v0.1 debugs the spine against this
case first**.

## 4. GPU kernel design

Three layers, and **only the third is judge work**:

| Layer | What it is | Who decides |
|---|---|---|
| Correctness | Numerical equivalence to a reference within tolerance | **A program.** Executed, not judged. |
| Performance | Latency, occupancy, bandwidth, register pressure | **A profiler.** Measured, not judged. |
| Design quality | Is the tiling sensible? Shared memory used well? Bank conflicts avoided? | **A judge.** |

This is why **verdicts don't have to come from an LLM** (`DESIGN.md` §4.2). A compile result and
a profiler reading are structurally `(criterion, target, value)` — identical to a judge verdict.

The payoff: **judge vs. program** measures judge accuracy against objective truth with zero
annotation cost. **program vs. human** validates the checker itself.

Latency is continuous, so performance waits for v0.2. That splits the case cleanly rather than
blocking it — correctness and design quality both work in v0.1, including the zero-cost
judge-vs-program pairing that makes the case valuable.

Also the purest example of **harness variance**: run the same kernel through the same benchmark
ten times, get ten numbers. A floor on everything downstream, unrelated to the judge.

## 5. Physical robot policy evaluation

The most hostile case, and mostly a pleasant surprise: **it maps onto the health-QA rubric pattern (case 2) almost exactly.** An
episode scored against a checklist — did it grasp appropriately, was motion smooth, did it
recover from the slip, was it safe — is the adaptive boolean rubric pattern with a different
payload. The rubric machinery transfers unchanged.

What genuinely differs:

- **Input is temporal and multi-modal** — video, proprioceptive trajectory, action sequence,
  possibly a language instruction. Frame sampling is **dataset preparation, upstream of
  `autoeval`** (`DESIGN.md` §2.1): the model consumes images, so turning video into images is the user's
  pipeline. The schema needs only multiple attachments and file references.
- **Judgments address time spans, not fields.** "The grasp failed at t≈3.2s" works only because
  `target` is an opaque selector string.
- **System variance dominates.** The same policy on the same task succeeds 7/10 times. Without
  variance decomposition that 30% is silently charged to the judge. This case is why
  `DESIGN.md` §3.1 exists.
- **The human ceiling is lower than intuition suggests** — people watching robot video disagree
  substantially on whether a partial success counts, which makes the ceiling load-bearing.

---

## What the hostile cases changed, and what they didn't

| | |
|---|---|
| **Covered by the general design** | The verdict primitive, criteria as pool + filter, `tags`, the three-number report, rubric lifecycle, blind overlapped annotation, the provider trait |
| **General mechanisms these cases motivated** | Verdict sources; continuous values; variance decomposition by source |
| **Firmly refused** | Executing kernels, driving robots, owning GPU sandboxes, extracting video frames |

The refusal line is the important one. A `program` source is a subprocess contract — "run this,
parse stdout as JSON." The moment `autoeval` manages CUDA toolchains or ROS nodes it has stopped
being case-agnostic.
