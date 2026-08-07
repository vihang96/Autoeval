# autoeval

An evaluation harness built on LLM-as-judge — and, because a judge you haven't measured is not
a measuring instrument, a way to measure and improve the judges themselves.

**Status: scaffold.** The workspace builds and the statistics crate has begun. Nothing else is
implemented yet.

```
define → run → measure agreement → optimize the judge → re-measure
```

## Why

Most eval tooling runs judges and reports their scores. Very little of it asks whether the
judge is any good, and almost none of it will then improve the judge for you. `autoeval` treats
agreement between the judge and ground truth as a first-class measurement, and separates the
two failures that "the judge is misaligned" usually conflates:

- **Bias** — the judge disagrees with humans.
- **Variance** — the judge disagrees with *itself* across repeated runs.

They have different fixes, and one number can't tell you which you have. So every report
carries three: judge vs. itself, human vs. human, and judge vs. human. The gap between them
says what to do next — and when to stop.

## Docs

| | |
|---|---|
| [`docs/DESIGN.md`](docs/DESIGN.md) | The design |
| [`docs/USE-CASES.md`](docs/USE-CASES.md) | The cases it's tested against |
| [`docs/PROVIDERS.md`](docs/PROVIDERS.md) | Provider layer and the API facts it depends on |
| [`docs/STACK.md`](docs/STACK.md) | Dependency selection and rationale |

## Layout

```
crates/
  agreement/   inter-rater statistics — pure, no I/O, no API key to test
  core/        samples, judges, criteria, verdicts, reports
  provider/    the Provider trait and capability descriptors
  store/       SQLite: runs, verdicts, annotations, response cache
  server/      annotation and rubric-review UI
  cli/         the `autoeval` binary
```

## Build

```sh
cargo test --workspace
cargo run -p autoeval-cli -- --help
```

Requires Rust 1.85+ (edition 2024). SQLite is statically linked; there is no system dependency.

## License

Apache-2.0.
