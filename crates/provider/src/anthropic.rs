//! Anthropic Messages API over raw HTTP.
//!
//! Raw HTTP rather than an SDK because there is no official Anthropic SDK for Rust
//! (`docs/PROVIDERS.md`); `reqwest` with hand-written request and response types is the
//! supported path for this language.
//!
//! Verdicts come back through `output_config.format` as a JSON-schema-constrained response, so
//! the parser and the schema cannot drift — both are built from the same [`crate::Asked`] list.

use crate::parse::{self, RawVerdicts};
use crate::{Capabilities, JudgeRequest, Outcome, Provider, Usage, check_capabilities};
use serde::Deserialize;

const ENDPOINT: &str = "https://api.anthropic.com/v1/messages";
const VERSION: &str = "2023-06-01";
const MAX_TOKENS: u32 = 16_000;

pub struct Anthropic {
    http: reqwest::Client,
    api_key: String,
    endpoint: String,
}

impl Anthropic {
    /// Reads `ANTHROPIC_API_KEY`. Absent is an error here rather than at the first call, so a
    /// misconfigured run fails before it has spent anything.
    pub fn from_env() -> Result<Self, String> {
        let api_key = std::env::var("ANTHROPIC_API_KEY")
            .map_err(|_| "ANTHROPIC_API_KEY is not set".to_string())?;
        Ok(Self::with_key(api_key))
    }

    pub fn with_key(api_key: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::new(),
            api_key: api_key.into(),
            endpoint: ENDPOINT.to_string(),
        }
    }

    /// Point at a different base URL — used to exercise the wire handling against a local stub.
    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self
    }

    fn body(&self, req: &JudgeRequest) -> serde_json::Value {
        let mut output_config = serde_json::json!({
            "format": {"type": "json_schema", "schema": parse::response_schema()},
        });
        // Omitted rather than defaulted when unset: sending an effort the judge did not ask for
        // is a cost decision made on the user's behalf.
        if let Some(effort) = req.effort {
            output_config["effort"] = serde_json::json!(effort.to_string());
        }
        serde_json::json!({
            "model": req.model,
            "max_tokens": MAX_TOKENS,
            "messages": [{"role": "user", "content": req.instructions}],
            "output_config": output_config,
        })
    }
}

/// Only the fields we act on. Unknown fields are ignored on purpose: this is someone else's
/// wire format and new ones appear without warning.
#[derive(Debug, Deserialize)]
struct Response {
    #[serde(default)]
    content: Vec<Block>,
    #[serde(default)]
    stop_reason: Option<String>,
    #[serde(default)]
    usage: WireUsage,
}

#[derive(Debug, Deserialize)]
struct Block {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    text: String,
}

#[derive(Debug, Default, Deserialize)]
struct WireUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: u64,
}

impl From<WireUsage> for Usage {
    fn from(w: WireUsage) -> Self {
        Usage {
            input_tokens: w.input_tokens,
            output_tokens: w.output_tokens,
            cache_read_input_tokens: w.cache_read_input_tokens,
            cache_creation_input_tokens: w.cache_creation_input_tokens,
            ..Usage::default()
        }
    }
}

/// Split out from the HTTP call so the wire handling is testable without a network or a key.
pub(crate) fn interpret(body: &str, req: &JudgeRequest) -> Outcome {
    let parsed: Response = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => return Outcome::failed(format!("response was not valid JSON: {e}")),
    };
    let usage: Usage = parsed.usage.into();

    // A refusal is an outcome, not a parse failure: expected on clinical content, and reports
    // count it as neither agreement nor disagreement.
    if parsed.stop_reason.as_deref() == Some("refusal") {
        return Outcome::Refused {
            category: None,
            usage: Usage {
                refused: true,
                ..usage
            },
        };
    }

    let Some(text) = parsed.content.iter().find(|b| b.kind == "text") else {
        return Outcome::failed(format!(
            "no text block in the response (stop_reason {:?})",
            parsed.stop_reason
        ));
    };

    let raw: RawVerdicts = match serde_json::from_str(&text.text) {
        Ok(v) => v,
        Err(e) => return Outcome::failed(format!("verdicts were not the agreed shape: {e}")),
    };

    match parse::validate(&req.asked, raw, req.repeat) {
        Ok(verdicts) => Outcome::Verdicts { verdicts, usage },
        Err(e) => Outcome::failed(e),
    }
}

#[async_trait::async_trait]
impl Provider for Anthropic {
    fn name(&self) -> &str {
        "anthropic"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            structured_output: true,
            effort: true,
            thinking: true,
            prompt_cache: true,
            batch: true,
            vision_max_px: Some(8000),
        }
    }

    async fn judge(&self, req: &JudgeRequest) -> Outcome {
        if let Some(why) = check_capabilities(req, &self.capabilities(), self.name()) {
            return Outcome::failed(why);
        }

        let sent = self
            .http
            .post(&self.endpoint)
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", VERSION)
            .header("content-type", "application/json")
            .json(&self.body(req))
            .send()
            .await;

        let resp = match sent {
            Ok(r) => r,
            Err(e) => return Outcome::failed(format!("request failed: {e}")),
        };

        let status = resp.status();
        let body = match resp.text().await {
            Ok(b) => b,
            Err(e) => return Outcome::failed(format!("could not read response: {e}")),
        };

        if !status.is_success() {
            // Kept as a failure, never cached, so a transient outage is not recorded as an
            // answer and replayed forever.
            return Outcome::failed(format!("HTTP {status}: {}", body.trim()));
        }
        interpret(&body, req)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Asked;
    use autoeval_core::criteria::Scale;
    use autoeval_core::judge::Effort;

    fn req() -> JudgeRequest {
        JudgeRequest {
            model: "claude-opus-5".into(),
            effort: Some(Effort::High),
            instructions: "Judge it.".into(),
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

    fn wire(text: &str, stop: &str) -> String {
        serde_json::json!({
            "content": [{"type": "text", "text": text}],
            "stop_reason": stop,
            "usage": {"input_tokens": 120, "output_tokens": 30, "cache_read_input_tokens": 100}
        })
        .to_string()
    }

    #[test]
    fn the_request_carries_effort_and_a_closed_schema_where_the_api_expects_them() {
        let b = Anthropic::with_key("k").body(&req());
        assert_eq!(b["model"], "claude-opus-5");
        // effort lives inside output_config, not at the top level
        assert_eq!(b["output_config"]["effort"], "high");
        assert_eq!(b["output_config"]["format"]["type"], "json_schema");
        assert_eq!(
            b["output_config"]["format"]["schema"]["additionalProperties"],
            false
        );
        assert!(b.get("effort").is_none(), "effort must not be top-level");

        // Unset effort is omitted, not defaulted.
        let mut bare = req();
        bare.effort = None;
        let b = Anthropic::with_key("k").body(&bare);
        assert!(b["output_config"].get("effort").is_none());
    }

    #[test]
    fn a_well_formed_answer_becomes_verdicts_with_usage() {
        let answer = r#"{"verdicts":[{"criterion":"queue","target":"output.label","value":"billing","rationale":"duplicate charge"}]}"#;
        match interpret(&wire(answer, "end_turn"), &req()) {
            Outcome::Verdicts { verdicts, usage } => {
                assert_eq!(verdicts.len(), 1);
                assert_eq!(usage.input_tokens, 120);
                assert_eq!(usage.cache_read_input_tokens, 100);
            }
            other => panic!("{other:?}"),
        }
    }

    /// A refusal is a first-class outcome. Treating it as a parse failure would make expected
    /// behaviour on sensitive content look like a bug, and would hide it from the report.
    #[test]
    fn a_refusal_is_an_outcome_rather_than_a_failure() {
        assert!(matches!(
            interpret(&wire("", "refusal"), &req()),
            Outcome::Refused { .. }
        ));
    }

    #[test]
    fn a_malformed_answer_fails_with_a_reason() {
        for (body, want) in [
            (wire("not json", "end_turn"), "not the agreed shape"),
            ("{ oops".to_string(), "not valid JSON"),
            (
                serde_json::json!({"content": [], "stop_reason": "max_tokens"}).to_string(),
                "no text block",
            ),
        ] {
            match interpret(&body, &req()) {
                Outcome::Failed { error, .. } => assert!(error.contains(want), "{error}"),
                other => panic!("expected failure, got {other:?}"),
            }
        }
    }

    #[test]
    fn contract_violations_survive_the_wire_layer() {
        let answer = r#"{"verdicts":[{"criterion":"queue","target":"output.label","value":"refunds","rationale":"r"}]}"#;
        match interpret(&wire(answer, "end_turn"), &req()) {
            Outcome::Failed { error, .. } => {
                assert!(error.contains("not one of the declared values"), "{error}")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn unknown_response_fields_are_ignored_rather_than_fatal() {
        let answer = r#"{"verdicts":[{"criterion":"queue","target":"output.label","value":"billing","rationale":"r"}]}"#;
        let body = serde_json::json!({
            "content": [{"type": "thinking", "thinking": "hmm"}, {"type": "text", "text": answer}],
            "stop_reason": "end_turn",
            "some_new_field": {"we": "do not know about"},
            "usage": {"input_tokens": 1, "output_tokens": 2}
        })
        .to_string();
        assert!(matches!(interpret(&body, &req()), Outcome::Verdicts { .. }));
    }
}
