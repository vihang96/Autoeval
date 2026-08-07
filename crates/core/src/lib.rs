//! Core types: samples, judges, criteria, verdicts, reports.
//! See `docs/DESIGN.md` §4.
pub mod verdict;
pub use verdict::{Repeat, RepeatKind, Source, Value, Verdict};
