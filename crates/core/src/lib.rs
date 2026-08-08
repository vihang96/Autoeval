//! Core types: samples, criteria, judges, verdicts, reports.
//! See `docs/DESIGN.md` §4 and `docs/CONTRACTS.md`.

pub mod annotation;
pub mod criteria;
pub mod error;
pub mod judge;
pub mod prompt;
pub mod report;
pub mod sample;
pub mod split;
pub mod target;
pub mod verdict;

/// Lowercase hex of a digest.
///
/// `sha2` 0.11 returns a `hybrid_array::Array`, which unlike its predecessor does not implement
/// `LowerHex`. Formatting identities in one place keeps that a single line to change, and the
/// known-answer test below pins the algorithm so a future bump cannot quietly alter what
/// "the same dataset" means.
pub(crate) fn hex(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write;
    bytes.as_ref().iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

pub use annotation::{Annotation, Annotations, Rater, Raters};
pub use criteria::{Criterion, CriterionKind, Scale};
pub use error::{Error, ErrorKind, Location, Result, Warning};
pub use judge::{Aggregate, Effort, Filter, Gates, Judge, Method, Mode, Vote};
pub use report::{BlindSpot, CriterionAgreement, Pairing, Report, Vocabulary};
pub use sample::{Attachment, Dataset, Sample, Tags};
pub use split::Split;
pub use verdict::{Repeat, RepeatKind, Source, Value, Verdict};

#[cfg(test)]
mod tests {
    /// Known-answer test from FIPS 180-2: SHA-256 of "abc". Dataset and judge identities are
    /// built on this, so a dependency bump that changed it would silently redefine whether two
    /// datasets are the same without any test failing.
    #[test]
    fn sha256_hex_matches_the_published_vector() {
        use sha2::{Digest, Sha256};
        assert_eq!(
            super::hex(Sha256::digest(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
