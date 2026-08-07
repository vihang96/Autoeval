//! Core types: samples, judges, criteria, verdicts, reports.
//! See `docs/DESIGN.md` §4.
pub mod report;
pub mod verdict;
pub use report::{BlindSpot, CriterionAgreement, Pairing, Report, Vocabulary};
pub use verdict::{Repeat, RepeatKind, Source, Value, Verdict};
