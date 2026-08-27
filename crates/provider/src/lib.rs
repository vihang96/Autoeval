//! Model backends and what a call to one produces.
//!
//! **Caching is not a provider concern.** `run` checks the cache before asking anyone, and
//! stores the normalised outcome afterwards. That keeps every provider a thin translator, makes
//! a cache hit cost nothing at all rather than the cheapest possible call, and means replay
//! works without a provider implementation behind it.

pub mod anthropic;
pub mod capabilities;
pub mod offline;
pub mod parse;
pub mod synthetic;

use autoeval_core::criteria::Scale;
use autoeval_core::judge::Effort;
use autoeval_core::verdict::Verdict;
use serde::{Deserialize, Serialize};

pub use anthropic::Anthropic;
pub use capabilities::{Capabilities, Usage};
pub use offline::Offline;
pub use synthetic::Synthetic;

/// One `(criterion, target)` the judge must answer, carrying enough to validate the answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asked {
    pub criterion: String,
    pub target: String,
    pub text: String,
    pub scale: Scale,
    #[serde(default)]
    pub values: Vec<String>,
}

/// Everything a backend needs for one call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JudgeRequest {
    pub model: String,
    pub effort: Option<Effort>,
    /// The fully rendered prompt: instructions, criteria and the sample content.
    pub instructions: String,
    pub asked: Vec<Asked>,
    pub sample_id: String,
    /// Which repeat this is. **Part of the cache key** — see [`JudgeRequest::cache_key`].
    pub repeat: u32,
}

impl JudgeRequest {
    /// Content hash of everything that could change the answer.
    ///
    /// **`repeat` is in the key on purpose** (`DESIGN.md` §8, invariant 1). Without it, the
    /// three calls of a `repeats = 3` run are one cache entry served three times, every repeat
    /// agrees with every other by construction, and the report announces a perfectly stable
    /// judge. That failure is silent and it invalidates the number the whole tool is built on.
    pub fn cache_key(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(self.model.as_bytes());
        h.update([0]);
        h.update(
            match self.effort {
                Some(e) => e.to_string(),
                None => "backend-default".into(),
            }
            .as_bytes(),
        );
        h.update([0]);
        h.update(self.instructions.as_bytes());
        h.update([0]);
        // Ordering is the caller's; two different orderings are two different prompts.
        for a in &self.asked {
            h.update(a.criterion.as_bytes());
            h.update([1]);
            h.update(a.target.as_bytes());
            h.update([1]);
            h.update(a.scale.to_string().as_bytes());
            h.update([1]);
            for v in &a.values {
                h.update(v.as_bytes());
                h.update([2]);
            }
            h.update([0]);
        }
        h.update(self.repeat.to_le_bytes());
        h.finalize().iter().fold(String::new(), |mut s, b| {
            use std::fmt::Write;
            let _ = write!(s, "{b:02x}");
            s
        })
    }
}

/// What a call produced.
///
/// Three-way rather than `Result`, because a refusal is neither a success nor a bug: it is
/// expected on clinical content (`USE-CASES.md` §2) and reports count it separately, as neither
/// agreement nor disagreement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    Verdicts {
        verdicts: Vec<Verdict>,
        #[serde(default)]
        usage: Usage,
    },
    Refused {
        #[serde(default)]
        category: Option<String>,
        #[serde(default)]
        usage: Usage,
    },
    Failed {
        error: String,
        #[serde(default)]
        attempts: u32,
    },
}

impl Outcome {
    pub fn failed(e: impl std::fmt::Display) -> Self {
        Self::Failed {
            error: e.to_string(),
            attempts: 1,
        }
    }

    pub fn usage(&self) -> Usage {
        match self {
            Self::Verdicts { usage, .. } | Self::Refused { usage, .. } => *usage,
            Self::Failed { .. } => Usage::default(),
        }
    }

    /// Whether this outcome is worth caching. Failures are not: a transient 500 recorded as the
    /// answer would make every later run reproduce an outage.
    pub fn is_cacheable(&self) -> bool {
        !matches!(self, Self::Failed { .. })
    }
}

#[async_trait::async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &str;
    fn capabilities(&self) -> Capabilities;
    async fn judge(&self, req: &JudgeRequest) -> Outcome;
}

/// Refuse a request the backend cannot honor, rather than running a different one.
///
/// A silently dropped `effort` yields a report describing a configuration that never happened,
/// which is worse than an error because it is believable (`docs/PROVIDERS.md`).
pub fn check_capabilities(req: &JudgeRequest, caps: &Capabilities, name: &str) -> Option<String> {
    if let Some(effort) = req.effort
        && !caps.effort
    {
        return Some(format!(
            "judge asks for effort `{effort}`, which `{name}` cannot honor; drop `effort` to \
             let the backend choose, or pick one that supports it"
        ));
    }
    if !caps.structured_output {
        return Some(format!(
            "`{name}` has no structured output, so verdicts would have to be scraped from prose"
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req() -> JudgeRequest {
        JudgeRequest {
            model: "claude-opus-5".into(),
            effort: Some(Effort::High),
            instructions: "Judge the ticket.".into(),
            asked: vec![Asked {
                criterion: "queue".into(),
                target: "output.label".into(),
                text: "Which queue?".into(),
                scale: Scale::Enum,
                values: vec!["billing".into(), "technical".into()],
            }],
            sample_id: "t-1".into(),
            repeat: 0,
        }
    }

    /// Invariant 1. If this ever passes with `assert_eq`, a variance run reports a perfectly
    /// stable judge without calling the model more than once.
    #[test]
    fn repeats_produce_distinct_cache_keys() {
        let a = req();
        let mut b = req();
        b.repeat = 1;
        assert_ne!(a.cache_key(), b.cache_key());
    }

    #[test]
    fn the_same_request_produces_the_same_key() {
        assert_eq!(req().cache_key(), req().cache_key());
    }

    #[test]
    fn anything_that_could_change_the_answer_changes_the_key() {
        let base = req().cache_key();

        let mut m = req();
        m.model = "claude-sonnet-5".into();
        assert_ne!(base, m.cache_key(), "model");

        let mut e = req();
        e.effort = Some(Effort::Low);
        assert_ne!(base, e.cache_key(), "effort");

        let mut i = req();
        i.instructions.push('.');
        assert_ne!(base, i.cache_key(), "instructions");

        let mut t = req();
        t.asked[0].target = "output.other".into();
        assert_ne!(base, t.cache_key(), "target");

        let mut v = req();
        v.asked[0].values.push("other".into());
        assert_ne!(base, v.cache_key(), "declared values");
    }

    /// The sample id is not hashed: the content is already in `instructions`, and hashing the
    /// id too would stop two identical requests from sharing an entry.
    #[test]
    fn the_sample_id_alone_does_not_change_the_key() {
        let mut other = req();
        other.sample_id = "t-99".into();
        assert_eq!(req().cache_key(), other.cache_key());
    }

    /// Field separators stop two different structures from hashing alike.
    #[test]
    fn adjacent_fields_cannot_be_confused_for_one_another() {
        let mut a = req();
        a.asked[0].criterion = "ab".into();
        a.asked[0].target = "c".into();
        let mut b = req();
        b.asked[0].criterion = "a".into();
        b.asked[0].target = "bc".into();
        assert_ne!(a.cache_key(), b.cache_key());
    }

    #[test]
    fn failures_are_never_cached() {
        assert!(!Outcome::failed("503").is_cacheable());
        assert!(
            Outcome::Refused {
                category: None,
                usage: Usage::default()
            }
            .is_cacheable()
        );
        assert!(
            Outcome::Verdicts {
                verdicts: vec![],
                usage: Usage::default()
            }
            .is_cacheable()
        );
    }

    #[test]
    fn outcomes_round_trip_so_the_cache_can_hold_them() {
        for o in [
            Outcome::Verdicts {
                verdicts: vec![],
                usage: Usage::default(),
            },
            Outcome::Refused {
                category: Some("clinical".into()),
                usage: Usage::default(),
            },
            Outcome::failed("boom"),
        ] {
            let s = serde_json::to_string(&o).unwrap();
            assert_eq!(serde_json::from_str::<Outcome>(&s).unwrap(), o);
        }
    }

    #[test]
    fn a_backend_that_cannot_honor_the_spec_is_refused_not_downgraded() {
        let caps = Capabilities {
            structured_output: true,
            effort: false,
            ..Capabilities::NONE
        };
        let msg = check_capabilities(&req(), &caps, "local").unwrap();
        assert!(msg.contains("effort `high`"), "{msg}");

        let ok = Capabilities {
            structured_output: true,
            effort: true,
            ..Capabilities::NONE
        };
        assert!(check_capabilities(&req(), &ok, "anthropic").is_none());
    }
}
