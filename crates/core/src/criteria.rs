//! Criteria — the unit a verdict attaches to (`docs/CONTRACTS.md` §2).

use crate::error::{Error, Location, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use strum::{Display, EnumString};

/// What a criterion's answers look like, and therefore which statistics are legal.
///
/// The `Ordinal` / `Continuous` distinction is the one that matters and the one most often got
/// wrong: **a Likert scale is ordinal, not continuous** (`docs/CONTRACTS.md` §2). Scored as
/// nominal it treats 4-vs-5 as being as bad as 1-vs-5; scored as continuous it claims the gap
/// from 1 to 2 equals the gap from 4 to 5.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Display, EnumString, Default,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Scale {
    #[default]
    Bool,
    /// Unordered categories. Every disagreement counts the same.
    Enum,
    /// Ordered categories. Needs distance-weighted agreement, so v0.2.
    Ordinal,
    /// Genuinely real-valued. Reports differently — no categories, no confusion matrix — which
    /// is the actual reason it waits for v0.2.
    Continuous,
}

impl Scale {
    /// v0.1 implements nominal statistics only.
    ///
    /// Note this is a property of the *criterion*, not of a stored [`crate::Value`]: an ordinal
    /// score is stored as `Value::Enum`, so the value alone cannot be used as the gate.
    pub fn is_supported_in_v0_1(self) -> bool {
        matches!(self, Self::Bool | Self::Enum)
    }

    /// Whether `values` must be declared. For `Ordinal` the declaration order *is* the scale
    /// order, which is why the ordering lives on the criterion and not on every verdict row.
    pub fn needs_values(self) -> bool {
        matches!(self, Self::Enum | Self::Ordinal)
    }
}

/// Aggregation hint. Our extension beyond arXiv:2503.23339, default off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum CriterionKind {
    MustHave,
    MustNotHave,
    ShouldHave,
}

fn default_weight() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Criterion {
    /// Unique within its pool.
    pub id: String,
    /// What the judge is asked.
    #[serde(default)]
    pub text: String,
    /// What it is asked about — an opaque selector (`crate::target`).
    pub target: String,
    #[serde(rename = "type", default)]
    pub scale: Scale,
    /// Closed set for `enum` / `ordinal`. For `ordinal`, in scale order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    /// Aggregation only. Default 1.
    #[serde(default = "default_weight")]
    pub weight: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<CriterionKind>,
}

impl Criterion {
    pub fn validate(&self, at: &Location) -> Result<()> {
        let bad = |m: String| Err(Error::invalid(at.clone(), m));

        if self.id.trim().is_empty() {
            return bad("criterion `id` must not be empty".into());
        }
        let me = format!("criterion `{}`", self.id);

        if self.text.trim().is_empty() {
            return bad(format!(
                "{me} has no `text`; it is what the judge is actually asked, so an empty one \
                 produces verdicts nobody can interpret"
            ));
        }
        if self.target.trim().is_empty() {
            return bad(format!("{me} has no `target`; see CONTRACTS.md §3"));
        }

        if self.scale.needs_values() {
            if self.values.len() < 2 {
                return bad(format!(
                    "{me} is `{}` and needs at least 2 `values`, found {}",
                    self.scale,
                    self.values.len()
                ));
            }
            let mut seen = BTreeSet::new();
            if let Some(dup) = self.values.iter().find(|v| !seen.insert(*v)) {
                return bad(format!("{me} lists the value `{dup}` twice"));
            }
        } else if !self.values.is_empty() {
            return bad(format!(
                "{me} is `{}`, which has no categories, but declares `values`",
                self.scale
            ));
        }

        if !self.weight.is_finite() || self.weight < 0.0 {
            return bad(format!(
                "{me} has weight {}; must be finite and non-negative",
                self.weight
            ));
        }
        Ok(())
    }
}

/// Reject duplicate ids across a pool. Verdicts are keyed by `(criterion_id, target)`, so two
/// criteria sharing an id do not collide loudly — they silently overwrite each other.
pub fn check_unique_ids(criteria: &[Criterion], at: &Location) -> Result<()> {
    let mut seen = BTreeSet::new();
    match criteria.iter().find(|c| !seen.insert(c.id.as_str())) {
        Some(dup) => Err(Error::invalid(
            at.clone(),
            format!("criterion id `{}` is used more than once", dup.id),
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at() -> Location {
        Location::file("judge.toml")
    }

    fn boolean(id: &str) -> Criterion {
        Criterion {
            id: id.into(),
            text: "Advises seeking emergency care".into(),
            target: "output.response".into(),
            scale: Scale::Bool,
            values: vec![],
            weight: 1.0,
            kind: None,
        }
    }

    fn message(c: &Criterion) -> String {
        c.validate(&at()).unwrap_err().to_string()
    }

    #[test]
    fn a_well_formed_boolean_criterion_passes() {
        assert!(boolean("c1").validate(&at()).is_ok());
    }

    #[test]
    fn enum_needs_at_least_two_categories() {
        let mut c = boolean("c1");
        c.scale = Scale::Enum;
        c.values = vec!["only".into()];
        assert!(message(&c).contains("at least 2 `values`, found 1"));
    }

    #[test]
    fn bool_may_not_declare_categories() {
        let mut c = boolean("c1");
        c.values = vec!["yes".into(), "no".into()];
        assert!(message(&c).contains("no categories, but declares `values`"));
    }

    #[test]
    fn duplicate_categories_are_rejected() {
        let mut c = boolean("c1");
        c.scale = Scale::Enum;
        c.values = vec!["a".into(), "b".into(), "a".into()];
        assert!(message(&c).contains("lists the value `a` twice"));
    }

    /// An empty question yields verdicts nobody can adjudicate, so it is an error rather than
    /// a default.
    #[test]
    fn empty_text_is_rejected() {
        let mut c = boolean("c1");
        c.text = "  ".into();
        assert!(message(&c).contains("has no `text`"));
    }

    #[test]
    fn negative_and_non_finite_weights_are_rejected() {
        for w in [-1.0, f64::NAN, f64::INFINITY] {
            let mut c = boolean("c1");
            c.weight = w;
            assert!(message(&c).contains("must be finite and non-negative"));
        }
    }

    #[test]
    fn duplicate_ids_across_a_pool_are_rejected() {
        let pool = [boolean("c1"), boolean("c2"), boolean("c1")];
        let e = check_unique_ids(&pool, &at()).unwrap_err().to_string();
        assert!(e.contains("`c1` is used more than once"), "{e}");
    }

    /// The gate is on the criterion, not the value — an ordinal score is stored as `Enum`.
    #[test]
    fn ordinal_and_continuous_are_declarable_but_not_supported_yet() {
        assert!(Scale::Bool.is_supported_in_v0_1());
        assert!(Scale::Enum.is_supported_in_v0_1());
        assert!(!Scale::Ordinal.is_supported_in_v0_1());
        assert!(!Scale::Continuous.is_supported_in_v0_1());
    }

    #[test]
    fn ordinal_declares_its_order_through_values() {
        let mut c = boolean("q1");
        c.scale = Scale::Ordinal;
        c.values = ["1", "2", "3", "4", "5"].map(String::from).to_vec();
        assert!(c.validate(&at()).is_ok());
        assert_eq!(c.values[0], "1");
    }
}
