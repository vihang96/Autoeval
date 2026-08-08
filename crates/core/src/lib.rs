//! Core types: samples, criteria, judges, verdicts, reports.
//! See `docs/DESIGN.md` §4 and `docs/CONTRACTS.md`.

pub mod criteria;
pub mod error;
pub mod judge;
pub mod report;
pub mod sample;
pub mod split;
pub mod target;
pub mod verdict;

pub use criteria::{Criterion, CriterionKind, Scale};
pub use error::{Error, ErrorKind, Location, Result, Warning};
pub use judge::{Aggregate, Effort, Filter, Gates, Judge, Method, Mode, Vote};
pub use report::{BlindSpot, CriterionAgreement, Pairing, Report, Vocabulary};
pub use sample::{Attachment, Dataset, Sample, Tags};
pub use split::Split;
pub use verdict::{Repeat, RepeatKind, Source, Value, Verdict};
