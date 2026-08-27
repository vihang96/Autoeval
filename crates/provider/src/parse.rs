//! Turning a model's answer into verdicts — `docs/CONTRACTS.md` §4.
//!
//! Kept apart from any backend because this is the part that can be tested without a network,
//! and it is where the rules that protect the numbers live. **Every rule here is enforced as an
//! error, never repaired.** A judge that silently skips a criterion produces a report with a
//! hole in it, and a hole is indistinguishable from agreement once it reaches a statistic.

use crate::Asked;
use autoeval_core::verdict::{Repeat, Source, Value, Verdict};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The shape a judge is asked to return. `value` is bare — `true`, `"billing"`, `3.5`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawVerdicts {
    pub verdicts: Vec<RawVerdict>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawVerdict {
    pub criterion: String,
    pub target: String,
    pub value: serde_json::Value,
    #[serde(default)]
    pub rationale: String,
}

/// The JSON Schema sent as `output_config.format`, built from what was asked.
///
/// `value` is a union of the three scalar forms rather than one type: verdicts share an array,
/// so they share an item schema, and a checklist can mix booleans with categories. The declared
/// scale is enforced in [`validate`] instead, where the error can name the criterion.
pub fn response_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "verdicts": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "criterion": {"type": "string"},
                        "target": {"type": "string"},
                        "value": {"type": ["boolean", "string", "number"]},
                        "rationale": {"type": "string"}
                    },
                    "required": ["criterion", "target", "value", "rationale"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["verdicts"],
        "additionalProperties": false
    })
}

/// Check a parsed answer against what was asked, and type it.
///
/// Returns verdicts in **the order they were asked for**, not the order they came back, so two
/// repeats of the same request are comparable row by row.
pub fn validate(asked: &[Asked], raw: RawVerdicts, repeat: u32) -> Result<Vec<Verdict>, String> {
    let mut by_key: std::collections::BTreeMap<(&str, &str), &RawVerdict> = Default::default();
    let mut seen = BTreeSet::new();

    for v in &raw.verdicts {
        let key = (v.criterion.as_str(), v.target.as_str());
        if !seen.insert(key) {
            return Err(format!(
                "answered `{}` on `{}` more than once",
                v.criterion, v.target
            ));
        }
        by_key.insert(key, v);
    }

    let wanted: BTreeSet<(&str, &str)> = asked
        .iter()
        .map(|a| (a.criterion.as_str(), a.target.as_str()))
        .collect();
    if let Some((c, t)) = seen.difference(&wanted).next() {
        return Err(format!("answered `{c}` on `{t}`, which was not asked for"));
    }

    let mut out = Vec::with_capacity(asked.len());
    for a in asked {
        let key = (a.criterion.as_str(), a.target.as_str());
        let Some(raw) = by_key.get(&key) else {
            return Err(format!(
                "no verdict for `{}` on `{}`; a missing answer becomes a hole in the report, \
                 not a disagreement",
                a.criterion, a.target
            ));
        };

        let value = Value::from_json(&raw.value, a.scale)
            .map_err(|e| format!("`{}` on `{}`: {e}", a.criterion, a.target))?;
        value
            .check_in(&a.values)
            .map_err(|e| format!("`{}` on `{}`: {e}", a.criterion, a.target))?;

        if raw.rationale.trim().is_empty() {
            return Err(format!(
                "`{}` on `{}` has no rationale; it is what humans adjudicate against and what \
                 the optimizer reads, so a bare score is unusable",
                a.criterion, a.target
            ));
        }

        out.push(Verdict {
            criterion: a.criterion.clone(),
            target: a.target.clone(),
            value,
            source: Source::Judge,
            rationale: raw.rationale.clone(),
            repeat: Repeat::judge(repeat),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use autoeval_core::criteria::Scale;

    fn asked() -> Vec<Asked> {
        vec![
            Asked {
                criterion: "queue".into(),
                target: "output.label".into(),
                text: "Which queue?".into(),
                scale: Scale::Enum,
                values: vec!["billing".into(), "technical".into()],
            },
            Asked {
                criterion: "urgent".into(),
                target: "output.label".into(),
                text: "Urgent?".into(),
                scale: Scale::Bool,
                values: vec![],
            },
        ]
    }

    fn raw(items: &[(&str, &str, serde_json::Value, &str)]) -> RawVerdicts {
        RawVerdicts {
            verdicts: items
                .iter()
                .map(|(c, t, v, r)| RawVerdict {
                    criterion: (*c).into(),
                    target: (*t).into(),
                    value: v.clone(),
                    rationale: (*r).into(),
                })
                .collect(),
        }
    }

    fn err(items: &[(&str, &str, serde_json::Value, &str)]) -> String {
        validate(&asked(), raw(items), 0).unwrap_err()
    }

    #[test]
    fn a_complete_answer_is_typed_and_ordered_as_asked() {
        // Deliberately returned in the wrong order.
        let v = validate(
            &asked(),
            raw(&[
                (
                    "urgent",
                    "output.label",
                    serde_json::json!(true),
                    "same-day SLA",
                ),
                (
                    "queue",
                    "output.label",
                    serde_json::json!("billing"),
                    "duplicate charge",
                ),
            ]),
            2,
        )
        .unwrap();

        assert_eq!(v.len(), 2);
        assert_eq!(v[0].criterion, "queue", "asked order, not answered order");
        assert_eq!(v[0].value, Value::Enum("billing".into()));
        assert_eq!(v[1].value, Value::Bool(true));
        assert!(
            v.iter()
                .all(|x| x.repeat.idx == 2 && x.source == Source::Judge)
        );
    }

    #[test]
    fn a_missing_verdict_is_an_error_not_a_gap() {
        let e = err(&[("queue", "output.label", serde_json::json!("billing"), "r")]);
        assert!(e.contains("no verdict for `urgent`"), "{e}");
        assert!(e.contains("hole in the report"), "{e}");
    }

    #[test]
    fn an_unasked_verdict_is_an_error() {
        let e = err(&[
            ("queue", "output.label", serde_json::json!("billing"), "r"),
            ("urgent", "output.label", serde_json::json!(true), "r"),
            ("invented", "output.label", serde_json::json!(true), "r"),
        ]);
        assert!(e.contains("`invented`"), "{e}");
        assert!(e.contains("not asked for"), "{e}");
    }

    #[test]
    fn a_duplicated_verdict_is_an_error() {
        let e = err(&[
            ("queue", "output.label", serde_json::json!("billing"), "r"),
            ("queue", "output.label", serde_json::json!("technical"), "r"),
            ("urgent", "output.label", serde_json::json!(true), "r"),
        ]);
        assert!(e.contains("more than once"), "{e}");
    }

    #[test]
    fn a_mistyped_value_is_an_error_not_a_coercion() {
        let e = err(&[
            ("queue", "output.label", serde_json::json!("billing"), "r"),
            ("urgent", "output.label", serde_json::json!("yes"), "r"),
        ]);
        assert!(e.contains("`urgent`"), "{e}");
        assert!(e.contains("expected true or false"), "{e}");
    }

    #[test]
    fn a_category_outside_the_declared_set_is_an_error() {
        let e = err(&[
            ("queue", "output.label", serde_json::json!("refunds"), "r"),
            ("urgent", "output.label", serde_json::json!(true), "r"),
        ]);
        assert!(e.contains("not one of the declared values"), "{e}");
    }

    /// A bare score is unusable by the optimizer and by whoever adjudicates it, so an empty
    /// rationale fails rather than storing a blank.
    #[test]
    fn an_empty_rationale_is_an_error() {
        let e = err(&[
            ("queue", "output.label", serde_json::json!("billing"), "r"),
            ("urgent", "output.label", serde_json::json!(true), "   "),
        ]);
        assert!(e.contains("no rationale"), "{e}");
    }

    #[test]
    fn the_schema_is_closed_so_extra_fields_cannot_slip_through() {
        let s = response_schema();
        assert_eq!(s["additionalProperties"], false);
        let item = &s["properties"]["verdicts"]["items"];
        assert_eq!(item["additionalProperties"], false);
        assert_eq!(item["required"].as_array().unwrap().len(), 4);
    }
}
