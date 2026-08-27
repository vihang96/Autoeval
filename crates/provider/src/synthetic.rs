//! A deterministic pseudo-judge, for fixtures and for exercising the pipeline offline.
//!
//! **This is not a judge and its verdicts mean nothing.** It exists so the whole path — expand,
//! prompt, call, validate, store, collapse, report — can be run and read without an API key,
//! and so the bundled example produces the same numbers on every machine.
//!
//! It is deliberately *unstable in a controlled way*: a fixed fraction of repeats disagree with
//! the others. A synthetic judge that always answered identically would make self-agreement
//! exactly 1.0, and a report whose most important number is degenerate teaches nothing about
//! whether the number is being computed.

use crate::{Asked, Capabilities, JudgeRequest, Outcome, Provider, Usage};
use autoeval_core::criteria::Scale;
use autoeval_core::verdict::{Repeat, Source, Value, Verdict};

/// Roughly one repeat in seven dissents. High enough to be visible in a small fixture, low
/// enough that the judge still looks like a judge rather than a coin.
const DISSENT_IN: u64 = 7;

#[derive(Debug, Clone, Default)]
pub struct Synthetic;

/// FNV-1a. Chosen for being short enough to read and stable across platforms and releases —
/// `DefaultHasher` guarantees neither, and a fixture that moves is not a fixture.
fn hash(parts: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in p.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x1000_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x1000_0000_01b3);
    }
    h
}

/// Which declared value the material points at, if it points at one.
///
/// A fixture judge that answered at random would exercise the plumbing and nothing else: every
/// report would show a hopeless judge, and a real bug that made a good judge look bad would be
/// invisible against that background. So this reads the material the way a crude judge would —
/// whichever candidate answer the text mentions most.
///
/// `None` on a tie, and a tie is the interesting case: it is what a genuinely ambiguous item
/// looks like, and those are the ones that should end up unstable.
fn from_material(instructions: &str, values: &[String]) -> Option<usize> {
    let haystack = instructions.to_lowercase();
    let counts: Vec<usize> = values
        .iter()
        .map(|v| haystack.matches(&v.to_lowercase()).count())
        .collect();
    let best = *counts.iter().max()?;
    if best == 0 {
        return None;
    }
    let mut winners = counts.iter().enumerate().filter(|(_, n)| **n == best);
    let (idx, _) = winners.next()?;
    winners.next().is_none().then_some(idx)
}

fn answer(req: &JudgeRequest, a: &Asked, repeat: u32) -> Option<Value> {
    let sample_id = req.sample_id.as_str();
    let settled = hash(&[sample_id, &a.criterion, &a.target]);
    let wobble = hash(&[sample_id, &a.criterion, &a.target, &repeat.to_string()]);
    let dissents = wobble.is_multiple_of(DISSENT_IN);

    match a.scale {
        Scale::Bool => Some(Value::Bool(settled.is_multiple_of(2) != dissents)),
        Scale::Enum | Scale::Ordinal => {
            if a.values.is_empty() {
                return None;
            }
            let n = a.values.len() as u64;
            // Read the material; fall back to the hash where it does not settle the question,
            // which leaves ambiguous items genuinely unstable across repeats.
            let (base, wobbles) = match from_material(&req.instructions, &a.values) {
                Some(i) => (i as u64, dissents),
                None => (settled % n, true),
            };
            let pick = if wobbles {
                (base + 1 + wobble % (n - 1).max(1)) % n
            } else {
                base
            };
            Some(Value::Enum(a.values[pick as usize].clone()))
        }
        // No fixture needs one yet, and inventing numbers would imply a statistic exists.
        Scale::Continuous => None,
    }
}

#[async_trait::async_trait]
impl Provider for Synthetic {
    fn name(&self) -> &str {
        "synthetic"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            structured_output: true,
            effort: true,
            thinking: false,
            prompt_cache: false,
            batch: false,
            vision_max_px: None,
        }
    }

    async fn judge(&self, req: &JudgeRequest) -> Outcome {
        let mut verdicts = Vec::with_capacity(req.asked.len());
        for a in &req.asked {
            let Some(value) = answer(req, a, req.repeat) else {
                return Outcome::failed(format!(
                    "the synthetic judge has no answer shape for `{}` ({})",
                    a.criterion, a.scale
                ));
            };
            verdicts.push(Verdict {
                criterion: a.criterion.clone(),
                target: a.target.clone(),
                value,
                source: Source::Judge,
                rationale: format!(
                    "synthetic fixture verdict for `{}` on `{}`; carries no meaning",
                    a.criterion, a.target
                ),
                repeat: Repeat::judge(req.repeat),
            });
        }
        Outcome::Verdicts {
            verdicts,
            usage: Usage {
                input_tokens: req.instructions.len() as u64 / 4,
                output_tokens: 40 * req.asked.len() as u64,
                ..Usage::default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;
    use autoeval_core::judge::Effort;

    fn asked(scale: Scale, values: &[&str]) -> Asked {
        Asked {
            criterion: "queue".into(),
            target: "output.label".into(),
            text: "Which queue?".into(),
            scale,
            values: values.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn req(sample: &str, repeat: u32, a: Asked) -> JudgeRequest {
        JudgeRequest {
            model: "synthetic".into(),
            effort: Some(Effort::High),
            instructions: "x".into(),
            asked: vec![a],
            sample_id: sample.into(),
            repeat,
        }
    }

    /// A fixture that moved between runs would not be a fixture.
    #[tokio::test]
    async fn the_same_request_always_gets_the_same_answer() {
        let a = asked(Scale::Enum, &["billing", "technical", "other"]);
        let one = Synthetic.judge(&req("t-1", 0, a.clone())).await;
        let two = Synthetic.judge(&req("t-1", 0, a)).await;
        assert_eq!(one, two);
    }

    #[tokio::test]
    async fn different_samples_get_different_answers() {
        let a = asked(Scale::Enum, &["billing", "technical", "other"]);
        let mut seen = std::collections::BTreeSet::new();
        for i in 0..20 {
            if let Outcome::Verdicts { verdicts, .. } =
                Synthetic.judge(&req(&format!("t-{i}"), 0, a.clone())).await
            {
                seen.insert(verdicts[0].value.category().unwrap());
            }
        }
        assert!(
            seen.len() > 1,
            "a fixture judge that answers one way tests nothing"
        );
    }

    /// The controlled instability: repeats must sometimes disagree, or self-agreement is 1.0
    /// by construction and the report's most important number is degenerate.
    #[tokio::test]
    async fn repeats_sometimes_disagree_but_usually_do_not() {
        let a = asked(Scale::Bool, &[]);
        let (mut same, mut total) = (0, 0);
        for i in 0..120 {
            let s = format!("t-{i}");
            let mut answers = Vec::new();
            for r in 0..3 {
                if let Outcome::Verdicts { verdicts, .. } =
                    Synthetic.judge(&req(&s, r, a.clone())).await
                {
                    answers.push(verdicts[0].value.clone());
                }
            }
            total += 1;
            if answers.windows(2).all(|w| w[0] == w[1]) {
                same += 1;
            }
        }
        let rate = same as f64 / total as f64;
        assert!(rate > 0.4, "too unstable to be judge-like: {rate}");
        assert!(rate < 0.95, "too stable to exercise self-agreement: {rate}");
    }

    #[tokio::test]
    async fn its_answers_satisfy_the_real_contract_checks() {
        let a = asked(Scale::Enum, &["billing", "technical", "other"]);
        let r = req("t-1", 1, a);
        let Outcome::Verdicts { verdicts, .. } = Synthetic.judge(&r).await else {
            panic!("expected verdicts")
        };
        // Round-trip through the same validator a real provider's answer goes through.
        let raw = parse::RawVerdicts {
            verdicts: verdicts
                .iter()
                .map(|v| parse::RawVerdict {
                    criterion: v.criterion.clone(),
                    target: v.target.clone(),
                    value: serde_json::json!(v.value.category().unwrap()),
                    rationale: v.rationale.clone(),
                })
                .collect(),
        };
        assert!(parse::validate(&r.asked, raw, 1).is_ok());
    }

    #[test]
    fn the_material_settles_the_answer_when_it_mentions_one_candidate() {
        let values = [
            "billing".to_string(),
            "technical".to_string(),
            "other".to_string(),
        ];
        assert_eq!(
            from_material("a BILLING dispute, billing again", &values),
            Some(0)
        );
        assert_eq!(from_material("nothing relevant here", &values), None);
        // A tie is left unsettled on purpose: that is what an ambiguous item looks like.
        assert_eq!(from_material("technical and other", &values), None);
    }

    #[tokio::test]
    async fn an_unambiguous_sample_is_answered_consistently_across_repeats() {
        let a = asked(Scale::Enum, &["billing", "technical", "other"]);
        let mut r = req("t-1", 0, a);
        r.instructions = "the customer reports a billing problem with billing".into();
        let mut answers = std::collections::BTreeSet::new();
        for repeat in 0..3 {
            r.repeat = repeat;
            if let Outcome::Verdicts { verdicts, .. } = Synthetic.judge(&r).await {
                answers.insert(verdicts[0].value.category().unwrap());
            }
        }
        assert_eq!(
            answers.len(),
            1,
            "clear material should not wobble: {answers:?}"
        );
        assert!(answers.contains("billing"));
    }

    #[tokio::test]
    async fn continuous_fails_loudly_rather_than_inventing_a_number() {
        let r = req("t-1", 0, asked(Scale::Continuous, &[]));
        assert!(matches!(Synthetic.judge(&r).await, Outcome::Failed { .. }));
    }
}
