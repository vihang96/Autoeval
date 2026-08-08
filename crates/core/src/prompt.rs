//! Rendering a judge and a sample into one prompt.
//!
//! Templating is deliberately four substitutions and no engine (`CONTRACTS.md`, "not
//! specified"). A judge prompt is read and edited by the person who wrote the rubric, and it is
//! also the thing the optimizer rewrites — both are better served by a format with no control
//! flow to get wrong.
//!
//! A judge with no `prompt` file gets the built-in for its mode. That is not a convenience:
//! starting a judge should take one file, and the built-in is the seed the optimizer evolves
//! from, so it has to be good enough to be a real baseline.

use crate::criteria::{Criterion, Scale};
use crate::judge::{Judge, Mode};
use crate::sample::Sample;

/// Instructions shared by every mode. Kept separate so the two built-ins differ only where they
/// genuinely differ, rather than drifting apart as either is edited.
const COMMON: &str = "\
Answer every criterion listed below, and only those criteria.

For each one give a `value` and a `rationale`. The rationale is not optional and not a summary
of the value: state the specific evidence in the material that decided it. It is read by people
adjudicating your answer against their own, so \"the response is adequate\" is not usable and
\"the response never mentions the 14-day window\" is.

If the material does not settle a criterion, answer with what the material supports rather than
what is likely to be true in general.";

const CHECKLIST: &str = "You are grading one item against a checklist.";

const CLASSIFY: &str = "\
You are assigning categories. For each criterion choose exactly one of its listed values — do \
not invent a value, and do not answer with more than one.";

/// The criteria block, as the judge sees it.
///
/// Targets are printed because one criterion can apply to several parts of one sample (a trace
/// step, an extracted field), and the answer has to say which one it is about.
pub fn criteria_block(asked: &[(&Criterion, String)]) -> String {
    asked
        .iter()
        .map(|(c, target)| {
            let scale = match c.scale {
                Scale::Bool => "answer true or false".to_string(),
                Scale::Enum | Scale::Ordinal => {
                    format!("answer with one of: {}", c.values.join(", "))
                }
                Scale::Continuous => "answer with a number".to_string(),
            };
            format!(
                "- criterion `{}` about `{}`\n  {}\n  ({scale})",
                c.id, target, c.text
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn section(name: &str, value: &serde_json::Value) -> String {
    let body = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
    format!("<{name}>\n{body}\n</{name}>")
}

/// The material a judge is shown.
///
/// Whole objects, not resolved targets: a criterion about `output.steps[2]` still needs the
/// steps before it to be judgeable, and core does not know which parts matter — that is exactly
/// the domain knowledge §2.1 keeps out of here.
pub fn material(sample: &Sample) -> String {
    let mut parts = vec![
        section("input", &sample.input),
        section("output", &sample.output),
    ];
    if let Some(r) = &sample.reference {
        parts.push(section("reference", r));
    }
    parts.join("\n\n")
}

/// Render the full prompt for one call.
///
/// `template` is the judge's prompt file if it has one. Substitutions are `{{input}}`,
/// `{{output}}`, `{{reference}}` and `{{criteria}}`; anything else is left alone, because a
/// prompt that legitimately contains braces should not be mangled.
pub fn render(
    judge: &Judge,
    sample: &Sample,
    asked: &[(&Criterion, String)],
    template: Option<&str>,
) -> String {
    let criteria = criteria_block(asked);

    let Some(t) = template else {
        let lead = match judge.mode {
            Mode::Checklist => CHECKLIST,
            Mode::Classify => CLASSIFY,
        };
        return format!(
            "{lead}\n\n{COMMON}\n\n<criteria>\n{criteria}\n</criteria>\n\n{}",
            material(sample)
        );
    };

    let empty = serde_json::Value::Null;
    t.replace(
        "{{input}}",
        &serde_json::to_string_pretty(&sample.input).unwrap_or_default(),
    )
    .replace(
        "{{output}}",
        &serde_json::to_string_pretty(&sample.output).unwrap_or_default(),
    )
    .replace(
        "{{reference}}",
        &serde_json::to_string_pretty(sample.reference.as_ref().unwrap_or(&empty))
            .unwrap_or_default(),
    )
    .replace("{{criteria}}", &criteria)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::judge::{Aggregate, Filter, Vote};
    use crate::report::Vocabulary;
    use serde_json::json;

    fn criterion(id: &str, scale: Scale, values: &[&str]) -> Criterion {
        Criterion {
            id: id.into(),
            text: "Is it right?".into(),
            target: "output.label".into(),
            scale,
            values: values.iter().map(|s| s.to_string()).collect(),
            weight: 1.0,
            kind: None,
        }
    }

    fn judge(mode: Mode) -> Judge {
        Judge {
            id: "j".into(),
            model: "m".into(),
            effort: None,
            mode,
            filter: Filter::All,
            repeats: 1,
            vote: Vote::Majority,
            prompt: None,
            vocabulary: Vocabulary::default(),
            criteria: vec![],
            aggregate: Aggregate::default(),
            path: "j.toml".into(),
            identity: "id".into(),
        }
    }

    fn sample() -> Sample {
        Sample {
            id: "t-1".into(),
            input: json!({"subject": "Charged twice"}),
            output: json!({"label": "billing"}),
            reference: Some(json!({"label": "billing"})),
            attachments: vec![],
            tags: Default::default(),
            criteria: None,
            split: Default::default(),
        }
    }

    #[test]
    fn the_builtin_names_the_criteria_their_targets_and_their_answer_space() {
        let c = criterion("queue", Scale::Enum, &["billing", "technical"]);
        let asked = vec![(&c, "output.label".to_string())];
        let p = render(&judge(Mode::Classify), &sample(), &asked, None);

        assert!(p.contains("criterion `queue` about `output.label`"));
        assert!(p.contains("answer with one of: billing, technical"));
        assert!(
            p.contains("exactly one of its listed values"),
            "classify lead"
        );
        assert!(p.contains("Charged twice"), "input is shown");
        assert!(p.contains("<reference>"), "reference is shown when present");
    }

    #[test]
    fn checklist_and_classify_differ_only_in_their_lead() {
        let c = criterion("ok", Scale::Bool, &[]);
        let asked = vec![(&c, "output".to_string())];
        let a = render(&judge(Mode::Checklist), &sample(), &asked, None);
        let b = render(&judge(Mode::Classify), &sample(), &asked, None);
        assert!(a.contains("grading one item against a checklist"));
        assert!(b.contains("assigning categories"));
        assert!(a.contains("answer true or false"));
        // The shared body is identical in both.
        assert!(a.contains(COMMON) && b.contains(COMMON));
    }

    #[test]
    fn a_sample_without_a_reference_omits_the_section_rather_than_showing_null() {
        let c = criterion("ok", Scale::Bool, &[]);
        let mut s = sample();
        s.reference = None;
        let p = render(&judge(Mode::Checklist), &s, &[(&c, "output".into())], None);
        assert!(!p.contains("<reference>"));
    }

    #[test]
    fn a_custom_template_substitutes_the_four_placeholders() {
        let c = criterion("queue", Scale::Enum, &["billing"]);
        let asked = vec![(&c, "output.label".to_string())];
        let t = "IN:{{input}} OUT:{{output}} REF:{{reference}} C:{{criteria}}";
        let p = render(&judge(Mode::Classify), &sample(), &asked, Some(t));

        assert!(p.starts_with("IN:{"));
        assert!(p.contains("Charged twice"));
        assert!(p.contains("C:- criterion `queue`"));
        assert!(!p.contains("{{"), "no placeholder left unsubstituted");
    }

    /// A prompt that legitimately contains braces must survive; only the four names are special.
    #[test]
    fn unknown_placeholders_are_left_alone() {
        let c = criterion("ok", Scale::Bool, &[]);
        let t = "keep {{this}} and {braces}";
        let p = render(
            &judge(Mode::Checklist),
            &sample(),
            &[(&c, "output".into())],
            Some(t),
        );
        assert_eq!(p, "keep {{this}} and {braces}");
    }

    /// One criterion over several targets must be distinguishable in the answer, or the two
    /// verdicts cannot be told apart.
    #[test]
    fn expanded_targets_each_get_their_own_line() {
        let c = criterion("step", Scale::Bool, &[]);
        let asked = vec![
            (&c, "output.steps[0]".to_string()),
            (&c, "output.steps[1]".to_string()),
        ];
        let block = criteria_block(&asked);
        assert!(block.contains("about `output.steps[0]`"));
        assert!(block.contains("about `output.steps[1]`"));
    }
}
