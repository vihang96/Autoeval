# autoeval — provider layer

How `autoeval` talks to models, and the API facts the design depends on.
See [`DESIGN.md`](DESIGN.md) for the rest.

## The trait

There is **no official Anthropic Rust SDK**. The third-party crates (`litellm-rust` v0.3.0
~3.3k downloads; `litellm-rs`, a gateway reimplementation) are pre-1.0 single-maintainer
projects, and the Python LiteLLM proxy would break the single-binary install. So: one trait,
two impls.

```
Provider
├─ anthropic      hand-rolled: reqwest → POST /v1/messages
│                 x-api-key + anthropic-version: 2023-06-01
├─ openai_compat  async-openai with a custom api_base
│                 → OpenAI, vLLM, LiteLLM proxy, OpenRouter, Ollama
├─ gemini         gemini-rust    (feature `gemini`, optional)
└─ ollama         ollama-rs      (feature `ollama`, optional — redundant with openai_compat)
```

Only Anthropic is hand-written, and only because no crate exists. It's also the impl whose
features the design leans on hardest, so owning it end to end is the right trade. See
[`STACK.md`](STACK.md) for why `progenitor` code-generation was considered and rejected.

The generic OpenAI-compatible impl buys the whole ecosystem for ~300 lines with no Python
dependency. If `litellm-rust` is wanted later it goes behind an optional cargo feature
implementing the same trait — never as the foundation.

**Multi-provider matters more here than in most projects.** Judges show **self-preference
bias** toward their own model family's outputs, which a single-provider tool cannot
investigate. arXiv:2503.23339 ran DeepSeek V3, GPT-4o, and o3-mini as alternate autoraters for
exactly this reason.

## Capability descriptors

**Every impl declares what it supports, and the judge validator rejects configs the backend
can't honor.** This is not fastidiousness: a shim that silently drops `effort` produces an
alignment report describing a judge configuration that never ran.

```rust
struct Capabilities {
    structured_output: bool,   // json_schema verdict extraction
    effort: bool,              // low..max — Anthropic only
    thinking: bool,
    prompt_cache: bool,
    batch: bool,
    vision: Option<u32>,       // max long-edge px
}
```

With four impls of differing capability this stops being bookkeeping. `effort` exists only on
Anthropic; prompt caching and Batches differ everywhere; a local Ollama model may not do
structured outputs at all. A judge spec written against Anthropic and pointed at a local model
must **fail loudly**, not quietly produce a report about a configuration that never ran.

## Anthropic features the design leans on

| Feature | Why it matters here |
|---|---|
| `output_config.format` (json_schema) | Reliable verdict extraction. **Assistant prefill 400s** on current models — this is the replacement. |
| `effort` (`low`…`max`) | A judge-configuration axis, and the replacement for `temperature`, which is **rejected with a 400** on `claude-opus-5` / `claude-sonnet-5`. |
| `cache_control` on the criteria prefix | Main cost lever on sweeps: ~0.1× reads, 1.25× writes. The minimum cacheable prefix is **512 tokens** on Opus 5, so short rubrics silently won't cache — **verify with `usage.cache_read_input_tokens`** rather than assuming savings. |
| Batches API | 50% off full dataset sweeps. Results return **out of order** — key by `custom_id`. |
| `stop_reason: "refusal"` + `stop_details` | Expected on clinical content. A distinct recorded outcome with a documented exclusion policy, never a parse failure. |
| Vision (2576px long edge, ≤ ~4784 tokens/image) | Handwritten documents. Consider tool-equipping the judge to crop/zoom rather than raising effort. |
| Adaptive thinking | On by default on Opus 5; the raw chain is never returned. **Judge rationale comes from the output schema, not from thinking blocks.** |

## Consequences for variance

Because `temperature`, `top_p`, and `top_k` are rejected on current models, **a judge cannot be
made deterministic by parameter**. That is why `DESIGN.md` §3.2 engineers variance down
(decomposition, constrained schemas, majority vote over repeats) rather than configuring it
away — and why majority-vote-over-K works at all: the model is stochastic by default.

## Usage capture is mandatory

Every response carries `usage`. The provider trait returns it alongside the verdict, and the
store persists it per call — input, output, `cache_creation_input_tokens`,
`cache_read_input_tokens`, wall time, retry count, refusals, estimated cost.

This is not telemetry. Two features read it back: the **cost/stability frontier**
(`DESIGN.md` §3.2) needs per-call cost to report "K=3 → 3× cost", and **prompt caching must be
verified** via `cache_read_input_tokens` rather than assumed, because a criteria prefix under
512 tokens silently fails to cache. A provider impl that discards `usage` breaks both.

Cost is computed from a per-model price table, not from the API. Keep it in one place and
version it — prices change, and a stale table produces confidently wrong cost reports.

## Caching

Two distinct caches, easily confused:

- **Ours** — content-addressed on `(model, effort, rendered_prompt, schema, repeat)`. Makes runs
  replayable and makes optimization affordable. **The `repeat` component is invariant #1 in
  `DESIGN.md` §8** — without it a variance run serves one response K times and reports perfect
  self-agreement.
- **Anthropic's prompt cache** — `cache_control` on the stable criteria prefix. Purely a cost
  lever; it does not affect variance, since sampling is still stochastic.

## Models

Default `claude-opus-5` for judges. `claude-sonnet-5` and `claude-haiku-4-5` matter for cost on
large sweeps and for cross-family panels. Model IDs are exact strings with no date suffix.
