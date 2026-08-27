//! Target selectors — `docs/CONTRACTS.md` §3.
//!
//! A `target` says *what part of a sample* a verdict is about. Core stores it as an opaque
//! string; this module is the optional resolver that the prompt renderer and the criteria
//! expander use, and it deliberately refuses to be clever:
//!
//! - Anything outside the dotted subset (`t=[3.2,4.1]`, `claim:3`) is **passed through
//!   verbatim**. That is what lets a robot trajectory span or a RAG claim work with no core
//!   change.
//! - A selector that parses but does not resolve is *still* one target. Resolution failure is
//!   the renderer's problem to report, not a reason to silently ask for zero verdicts.
//!
//! `[*]` is the sole exception on both counts: it is the only form whose target set depends on
//! the sample, so it is the only one that can fail here.

use crate::sample::Sample;
use serde_json::Value as Json;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ExpandError(String);

type Result<T> = std::result::Result<T, ExpandError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Root {
    Input,
    Output,
    Reference,
}

impl Root {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "input" => Some(Self::Input),
            "output" => Some(Self::Output),
            "reference" => Some(Self::Reference),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
            Self::Reference => "reference",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Seg {
    Field(String),
    Index(usize),
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Path {
    root: Root,
    segs: Vec<Seg>,
}

impl Path {
    fn has_wildcard(&self) -> bool {
        self.segs.contains(&Seg::All)
    }
}

/// `None` for anything outside the dotted subset — the verbatim case, not an error.
fn parse(selector: &str) -> Option<Path> {
    let split = selector.find(['.', '[']).unwrap_or(selector.len());
    let root = Root::parse(&selector[..split])?;
    let mut rest = &selector[split..];
    let mut segs = Vec::new();

    while !rest.is_empty() {
        let seg = if let Some(tail) = rest.strip_prefix('.') {
            let end = tail.find(['.', '[']).unwrap_or(tail.len());
            if end == 0 {
                return None; // `output..x` or a trailing dot
            }
            rest = &tail[end..];
            Seg::Field(tail[..end].to_string())
        } else {
            // Anything that is neither `.field` nor `[..]` leaves the dotted subset.
            let tail = rest.strip_prefix('[')?;
            let close = tail.find(']')?;
            let inner = &tail[..close];
            rest = &tail[close + 1..];
            match inner {
                "*" => Seg::All,
                n => Seg::Index(n.parse().ok()?),
            }
        };
        segs.push(seg);
    }
    Some(Path { root, segs })
}

fn root_of(sample: &Sample, root: Root) -> Option<&Json> {
    match root {
        Root::Input => Some(&sample.input),
        Root::Output => Some(&sample.output),
        Root::Reference => sample.reference.as_ref(),
    }
}

fn step<'a>(value: &'a Json, seg: &Seg) -> Option<&'a Json> {
    match seg {
        Seg::Field(f) => value.get(f),
        Seg::Index(i) => value.get(i),
        Seg::All => None,
    }
}

/// The concrete targets a criterion's selector expands to for one sample.
///
/// Returns exactly one target for every form except `[*]`, whatever the sample contains.
pub fn expand(selector: &str, sample: &Sample) -> Result<Vec<String>> {
    let verbatim = || vec![selector.to_string()];

    let Some(path) = parse(selector) else {
        return Ok(verbatim());
    };
    if !path.has_wildcard() {
        return Ok(verbatim());
    }

    let start = root_of(sample, path.root).ok_or_else(|| {
        ExpandError(format!(
            "`{selector}` expands over `{}`, which this sample does not have",
            path.root.name()
        ))
    })?;

    let mut out = Vec::new();
    walk(
        start,
        &path.segs,
        path.root.name().to_string(),
        selector,
        &mut out,
    )?;
    Ok(out)
}

fn walk(
    value: &Json,
    segs: &[Seg],
    prefix: String,
    selector: &str,
    out: &mut Vec<String>,
) -> Result<()> {
    let Some((seg, rest)) = segs.split_first() else {
        out.push(prefix);
        return Ok(());
    };

    match seg {
        Seg::All => {
            let items = value.as_array().ok_or_else(|| {
                ExpandError(format!(
                    "`{selector}` expects `{prefix}` to be an array, found {}",
                    kind_of(value)
                ))
            })?;
            for (i, item) in items.iter().enumerate() {
                walk(item, rest, format!("{prefix}[{i}]"), selector, out)?;
            }
            Ok(())
        }
        seg => {
            // Only reachable while heading towards a `[*]`, so a miss is fatal rather than
            // verbatim: we cannot know how many targets were intended.
            let next = step(value, seg).ok_or_else(|| {
                ExpandError(format!(
                    "`{selector}` expands over an array, but `{}` is not present in this sample",
                    join(&prefix, seg)
                ))
            })?;
            walk(next, rest, join(&prefix, seg), selector, out)
        }
    }
}

fn join(prefix: &str, seg: &Seg) -> String {
    match seg {
        Seg::Field(f) => format!("{prefix}.{f}"),
        Seg::Index(i) => format!("{prefix}[{i}]"),
        Seg::All => format!("{prefix}[*]"),
    }
}

fn kind_of(v: &Json) -> &'static str {
    match v {
        Json::Null => "null",
        Json::Bool(_) => "a boolean",
        Json::Number(_) => "a number",
        Json::String(_) => "a string",
        Json::Array(_) => "an array",
        Json::Object(_) => "an object",
    }
}

/// The value a concrete (already expanded) target points at, for the prompt renderer.
///
/// `None` when the selector is outside the dotted subset or does not resolve — both of which
/// are the renderer's to report. A selector still containing `[*]` never resolves; expand first.
pub fn resolve<'a>(target: &str, sample: &'a Sample) -> Option<&'a Json> {
    let path = parse(target)?;
    if path.has_wildcard() {
        return None;
    }
    path.segs
        .iter()
        .try_fold(root_of(sample, path.root)?, |v, seg| step(v, seg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample(output: Json) -> Sample {
        Sample {
            id: "s1".into(),
            input: json!({"task": "refund"}),
            output,
            reference: None,
            attachments: vec![],
            tags: Default::default(),
            criteria: None,
            split: Default::default(),
        }
    }

    fn trace() -> Sample {
        sample(json!({
            "steps": [
                {"tool": "search", "result": {"ok": true}},
                {"tool": "refund", "result": {"ok": false}},
                {"tool": "notify", "result": {"ok": true}}
            ],
            "answer": "needs approval"
        }))
    }

    #[test]
    fn a_plain_selector_is_one_target() {
        assert_eq!(
            expand("output.answer", &trace()).unwrap(),
            ["output.answer"]
        );
    }

    /// The property that keeps the harness case-agnostic.
    #[test]
    fn unparseable_selectors_pass_through_verbatim() {
        for weird in ["t=[3.2,4.1]", "claim:3", "", "whatever the caller means"] {
            assert_eq!(expand(weird, &trace()).unwrap(), [weird]);
        }
    }

    /// A parseable selector that does not resolve is still exactly one target. Returning zero
    /// would silently drop a criterion from the run.
    #[test]
    fn a_selector_that_does_not_resolve_is_still_one_target() {
        assert_eq!(
            expand("output.missing.deeply", &trace()).unwrap(),
            ["output.missing.deeply"]
        );
    }

    #[test]
    fn wildcard_yields_one_target_per_element() {
        assert_eq!(
            expand("output.steps[*]", &trace()).unwrap(),
            ["output.steps[0]", "output.steps[1]", "output.steps[2]"]
        );
    }

    #[test]
    fn wildcard_composes_with_a_trailing_field() {
        assert_eq!(
            expand("output.steps[*].result", &trace()).unwrap(),
            [
                "output.steps[0].result",
                "output.steps[1].result",
                "output.steps[2].result"
            ]
        );
    }

    /// A trace with no steps asks nothing — correct, not an error.
    #[test]
    fn wildcard_over_an_empty_array_yields_no_targets() {
        let s = sample(json!({"steps": []}));
        assert!(expand("output.steps[*]", &s).unwrap().is_empty());
    }

    #[test]
    fn wildcard_over_a_non_array_is_an_error_naming_what_it_found() {
        let s = sample(json!({"steps": "not a list"}));
        let e = expand("output.steps[*]", &s).unwrap_err().to_string();
        assert!(e.contains("expects `output.steps` to be an array"), "{e}");
        assert!(e.contains("found a string"), "{e}");
    }

    /// Unlike the no-wildcard case, a missing path here is fatal: the intended target count is
    /// unknowable, and guessing zero would drop the criterion.
    #[test]
    fn wildcard_through_a_missing_field_is_an_error() {
        let e = expand("output.absent[*]", &trace())
            .unwrap_err()
            .to_string();
        assert!(e.contains("`output.absent` is not present"), "{e}");
    }

    #[test]
    fn wildcard_over_an_absent_reference_names_the_root() {
        let e = expand("reference.items[*]", &trace())
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("`reference`, which this sample does not have"),
            "{e}"
        );
    }

    #[test]
    fn nested_wildcards_take_the_cross_product() {
        let s = sample(json!({"rows": [{"cells": [1, 2]}, {"cells": [3]}]}));
        assert_eq!(
            expand("output.rows[*].cells[*]", &s).unwrap(),
            [
                "output.rows[0].cells[0]",
                "output.rows[0].cells[1]",
                "output.rows[1].cells[0]"
            ]
        );
    }

    #[test]
    fn resolve_reaches_fields_indexes_and_roots() {
        let t = trace();
        assert_eq!(resolve("output.answer", &t).unwrap(), "needs approval");
        assert_eq!(resolve("output.steps[1].tool", &t).unwrap(), "refund");
        assert_eq!(resolve("input.task", &t).unwrap(), "refund");
        assert!(resolve("output", &t).unwrap().is_object());
    }

    #[test]
    fn resolve_declines_the_cases_it_cannot_answer() {
        let t = trace();
        assert!(
            resolve("output.steps[*]", &t).is_none(),
            "must expand first"
        );
        assert!(resolve("t=[3.2,4.1]", &t).is_none(), "outside the subset");
        assert!(resolve("output.nope", &t).is_none(), "absent");
        assert!(resolve("reference.x", &t).is_none(), "absent root");
        assert!(resolve("output.steps[9]", &t).is_none(), "out of range");
    }

    #[test]
    fn malformed_dotted_paths_fall_back_to_verbatim_rather_than_panicking() {
        for bad in ["output.", "output..x", "output[", "output[abc]", "output[1"] {
            assert!(parse(bad).is_none(), "{bad} should not parse");
            assert_eq!(expand(bad, &trace()).unwrap(), [bad]);
        }
    }
}
