//! The offline provider — refuses every call, by design.
//!
//! `run` consults the response cache before any provider is asked, so with a pre-recorded cache
//! this drives the whole pipeline with no key and no network. On a miss it fails loudly and
//! names the request, because the alternative — quietly calling out, or quietly skipping — is
//! how an "offline" run turns into a bill or a hole in a report.

use crate::{Capabilities, JudgeRequest, Outcome, Provider};

#[derive(Debug, Clone, Default)]
pub struct Offline;

#[async_trait::async_trait]
impl Provider for Offline {
    fn name(&self) -> &str {
        "offline"
    }

    fn capabilities(&self) -> Capabilities {
        // Claims everything: it never runs, so it can never fail to honor a spec. Refusing on
        // capability grounds would hide the real reason a request could not be served.
        Capabilities {
            structured_output: true,
            effort: true,
            thinking: true,
            prompt_cache: true,
            batch: true,
            vision_max_px: Some(u32::MAX),
        }
    }

    async fn judge(&self, req: &JudgeRequest) -> Outcome {
        Outcome::failed(format!(
            "no recorded response for sample `{}` repeat {} (cache key {}). This run is \
             offline; record it with a real provider first, or pass --provider anthropic.",
            req.sample_id,
            req.repeat,
            &req.cache_key()[..12]
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use autoeval_core::judge::Effort;

    #[tokio::test]
    async fn every_call_fails_and_says_which_one() {
        let req = JudgeRequest {
            model: "m".into(),
            effort: Some(Effort::High),
            instructions: "x".into(),
            asked: vec![],
            sample_id: "t-7".into(),
            repeat: 2,
        };
        match Offline.judge(&req).await {
            Outcome::Failed { error, .. } => {
                assert!(error.contains("sample `t-7`"), "{error}");
                assert!(error.contains("repeat 2"), "{error}");
            }
            other => panic!("expected a failure, got {other:?}"),
        }
    }
}
