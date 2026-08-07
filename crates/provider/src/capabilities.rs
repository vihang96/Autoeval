//! What a backend can actually honor, and what a call cost.
//!
//! With several impls of differing capability this stops being bookkeeping: a judge spec
//! written against Anthropic and pointed at a local model must fail loudly, not quietly
//! produce a report about a configuration that never ran (`docs/PROVIDERS.md`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    /// json_schema-constrained output — how verdicts are extracted reliably.
    pub structured_output: bool,
    /// `effort` low..max. Anthropic only.
    pub effort: bool,
    pub thinking: bool,
    pub prompt_cache: bool,
    pub batch: bool,
    /// Max image long-edge in pixels, if vision is supported at all.
    pub vision_max_px: Option<u32>,
}

impl Capabilities {
    /// Nothing supported — a sensible floor for a minimal OpenAI-compatible endpoint.
    pub const NONE: Self = Self {
        structured_output: false,
        effort: false,
        thinking: false,
        prompt_cache: false,
        batch: false,
        vision_max_px: None,
    };
}

/// Per-call usage. Persisted as rows, not log lines: the cost/stability frontier and prompt
/// cache verification both read it back (`docs/DESIGN.md` §4.3).
///
/// Field names follow the OpenTelemetry GenAI semantic conventions so traces and columns share
/// one vocabulary.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_input_tokens: u64,
    pub cache_creation_input_tokens: u64,
    pub duration_ms: u64,
    pub retries: u32,
    pub refused: bool,
}

impl Usage {
    /// Whether the prompt cache actually engaged. Worth checking rather than assuming: a
    /// criteria prefix under the model's minimum silently fails to cache.
    pub fn cache_hit(&self) -> bool {
        self.cache_read_input_tokens > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_hit_reflects_read_tokens() {
        assert!(!Usage::default().cache_hit());
        assert!(
            Usage {
                cache_read_input_tokens: 2048,
                ..Default::default()
            }
            .cache_hit()
        );
    }
}
