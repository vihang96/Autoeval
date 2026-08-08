//! The verdict primitive — `docs/DESIGN.md` §4.1.
//!
//! `(criterion, target, value, source, rationale, repeat)`. A verdict can't be a scalar, a
//! sample can't be `{input, output}`, and a target can't be a field name; retrofitting any of
//! the three would break every stored run.

use crate::criteria::Scale;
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
    /// Read a bare JSON value against a declared scale.
    ///
    /// Bare because that is what both a judge and a human write: `true`, `"correct"`, `3.5` —
    /// not `{"type": "bool", "value": true}`. The tagged form is how we *store* it.
    ///
    /// **Type mismatches are errors, never coercions** (`CONTRACTS.md` §4). `"yes"` for a bool
    /// is a judge that did not follow its schema, and quietly reading it as `true` would put a
    /// guess into the agreement numbers.
    pub fn from_json(json: &serde_json::Value, scale: Scale) -> Result<Self, String> {
        use serde_json::Value as J;
        match (scale, json) {
            (Scale::Bool, J::Bool(b)) => Ok(Self::Bool(*b)),
            (Scale::Enum | Scale::Ordinal, J::String(s)) => Ok(Self::Enum(s.clone())),
            (Scale::Continuous, J::Number(n)) => n
                .as_f64()
                .map(Self::Continuous)
                .ok_or_else(|| format!("{n} is not representable as a number")),
            _ => Err(format!(
                "expected {}, found {}",
                match scale {
                    Scale::Bool => "true or false",
                    Scale::Enum | Scale::Ordinal => "one of the declared values, as a string",
                    Scale::Continuous => "a number",
                },
                describe(json)
            )),
        }
    }

    /// Reject a category outside the criterion's closed set. Separate from [`Self::from_json`]
    /// because a well-typed answer can still be an invented category.
    pub fn check_in(&self, allowed: &[String]) -> Result<(), String> {
        match self {
            Self::Enum(s) if !allowed.is_empty() && !allowed.iter().any(|a| a == s) => {
                Err(format!(
                    "`{s}` is not one of the declared values ({})",
                    allowed.join(", ")
                ))
            }
            _ => Ok(()),
        }
    }

    /// The category an agreement statistic sees. `None` for continuous, which has no category.
    pub fn category(&self) -> Option<String> {
        match self {
            Self::Bool(b) => Some(b.to_string()),
            Self::Enum(s) => Some(s.clone()),
            Self::Continuous(_) => None,
        }
    }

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

fn describe(j: &serde_json::Value) -> String {
    use serde_json::Value as J;
    match j {
        J::Null => "null".into(),
        J::Bool(b) => format!("the boolean {b}"),
        J::Number(n) => format!("the number {n}"),
        J::String(s) => format!("the string `{s}`"),
        J::Array(_) => "an array".into(),
        J::Object(_) => "an object".into(),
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

#[cfg(test)]
mod value_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bare_values_read_against_their_declared_scale() {
        assert_eq!(
            Value::from_json(&json!(true), Scale::Bool).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            Value::from_json(&json!("correct"), Scale::Enum).unwrap(),
            Value::Enum("correct".into())
        );
        assert_eq!(
            Value::from_json(&json!("4"), Scale::Ordinal).unwrap(),
            Value::Enum("4".into())
        );
        assert_eq!(
            Value::from_json(&json!(3.5), Scale::Continuous).unwrap(),
            Value::Continuous(3.5)
        );
    }

    /// The contract rule that matters: a judge that answers "yes" to a boolean did not follow
    /// its schema, and reading that as `true` would put a guess into the agreement numbers.
    #[test]
    fn a_type_mismatch_is_an_error_not_a_coercion() {
        let e = Value::from_json(&json!("yes"), Scale::Bool).unwrap_err();
        assert!(e.contains("expected true or false"), "{e}");
        assert!(e.contains("the string `yes`"), "{e}");

        assert!(Value::from_json(&json!(1), Scale::Bool).is_err());
        assert!(Value::from_json(&json!(true), Scale::Enum).is_err());
        assert!(Value::from_json(&json!("3.5"), Scale::Continuous).is_err());
    }

    #[test]
    fn an_invented_category_is_rejected_even_though_it_is_well_typed() {
        let allowed = ["billing".to_string(), "technical".to_string()];
        assert!(Value::Enum("billing".into()).check_in(&allowed).is_ok());
        let e = Value::Enum("refunds".into())
            .check_in(&allowed)
            .unwrap_err();
        assert!(
            e.contains("`refunds` is not one of the declared values"),
            "{e}"
        );
    }

    #[test]
    fn categories_are_what_agreement_sees() {
        assert_eq!(Value::Bool(false).category().unwrap(), "false");
        assert_eq!(Value::Enum("x".into()).category().unwrap(), "x");
        assert!(Value::Continuous(1.0).category().is_none());
    }
}
