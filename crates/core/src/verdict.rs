//! The verdict primitive — `docs/DESIGN.md` §4.1.
//!
//! `(criterion, target, value, source, rationale, repeat)`. A verdict can't be a scalar, a
//! sample can't be `{input, output}`, and a target can't be a field name; retrofitting any of
//! the three would break every stored run.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

/// Who produced a verdict. Only `Judge` is the artifact under test; the other two are ground
/// truth (`docs/DESIGN.md` §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Display, EnumString)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Source {
    Judge,
    Program,
    Human,
}

impl Source {
    /// Whether verdicts from this source can serve as ground truth to measure against.
    pub fn is_ground_truth(self) -> bool {
        matches!(self, Self::Program | Self::Human)
    }
}

/// Which kind of repetition a verdict belongs to. v0.1 only exercises `Judge`, but typing it
/// now means variance decomposition (`docs/DESIGN.md` §3.1) isn't a migration later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Display, EnumString)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum RepeatKind {
    /// The system under test emitted a different output.
    System,
    /// The measuring apparatus read the same output differently.
    Harness,
    /// The judge scored the same output differently.
    Judge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Repeat {
    pub kind: RepeatKind,
    pub idx: u32,
}

impl Repeat {
    pub fn judge(idx: u32) -> Self {
        Self {
            kind: RepeatKind::Judge,
            idx,
        }
    }
}

impl Default for Repeat {
    fn default() -> Self {
        Self::judge(0)
    }
}

/// A verdict's value. `Continuous` is typed in v0.1 but rejected at report time — never
/// silently coerced to ordinal (`docs/DESIGN.md` §4.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", tag = "type", content = "value")]
pub enum Value {
    Bool(bool),
    Enum(String),
    Continuous(f64),
}

impl Value {
    /// v0.1 implements discrete statistics only.
    ///
    /// **Not sufficient on its own as the v0.1 gate.** An `ordinal` criterion (a Likert scale)
    /// stores its score as `Enum`, because the ordering belongs to the criterion rather than to
    /// each row (`docs/CONTRACTS.md` §2) — so it passes this check while still needing
    /// distance-weighted statistics we do not have. Scale type must be gated on the criterion's
    /// declared `type`; this only catches values no discrete statistic can accept at all.
    pub fn is_supported_in_v0_1(&self) -> bool {
        !matches!(self, Self::Continuous(_))
    }
}

/// One verdict about one target.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    /// Criterion id, resolved from the judge's pool.
    pub criterion: String,
    /// Opaque selector: whole sample, a field (`reference.invoice_date`), a claim, a step, or
    /// a time span (`t=[3.2,4.1]`). Keeping this a string is what lets temporal targets work
    /// without a core change.
    pub target: String,
    pub value: Value,
    pub source: Source,
    /// The judge's reasoning. Part of scoring, not debugging output: humans adjudicate against
    /// it and the optimizer consumes it as reflective signal. Empty for `Source::Program`.
    #[serde(default)]
    pub rationale: String,
    #[serde(default)]
    pub repeat: Repeat,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_and_human_are_ground_truth_but_judge_is_not() {
        assert!(Source::Program.is_ground_truth());
        assert!(Source::Human.is_ground_truth());
        assert!(!Source::Judge.is_ground_truth());
    }

    #[test]
    fn continuous_is_representable_but_not_yet_supported() {
        assert!(Value::Bool(true).is_supported_in_v0_1());
        assert!(Value::Enum("correct".into()).is_supported_in_v0_1());
        assert!(!Value::Continuous(12.5).is_supported_in_v0_1());
    }

    #[test]
    fn verdict_round_trips_through_json() {
        let v = Verdict {
            criterion: "c1".into(),
            target: "reference.invoice_date".into(),
            value: Value::Enum("correct".into()),
            source: Source::Judge,
            rationale: "The extracted date matches the scan.".into(),
            repeat: Repeat::judge(2),
        };
        let json = serde_json::to_string(&v).unwrap();
        assert_eq!(serde_json::from_str::<Verdict>(&json).unwrap(), v);
    }
}
