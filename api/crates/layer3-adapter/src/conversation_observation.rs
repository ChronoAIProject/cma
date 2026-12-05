//! Provider-neutral observations delivered through the ordered conversation journal.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationDescriptionSource {
    ProviderTitle,
    PromptPreview,
}

/// Exact input evidence, consumed by the domain without persisting another transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConversationDescriptionInput {
    Current(String),
    First(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConversationMetadata {
    pub working_directory: Option<String>,
    pub description: Option<String>,
    pub description_source: Option<ConversationDescriptionSource>,
    pub description_input: Option<ConversationDescriptionInput>,
}

/// Actual provider counters, never estimates based on content or context size.
#[derive(Clone, PartialEq, Eq)]
pub struct ConversationUsage {
    pub turn_id: String,
    pub input_tokens: u64,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: u64,
    pub last_input_tokens: u64,
    pub last_cached_input_tokens: Option<u64>,
    pub last_output_tokens: u64,
    pub context_used: u64,
    pub context_window: Option<u64>,
    /// An explicit context-full sentinel reset the provider's consumed counters.
    pub counters_reset: bool,
}

impl fmt::Debug for ConversationUsage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Existing unsequenced update receipts hash this representation.
        let mut usage = f.debug_struct("ConversationUsage");
        usage
            .field("turn_id", &self.turn_id)
            .field("input_tokens", &self.input_tokens)
            .field("output_tokens", &self.output_tokens)
            .field("last_input_tokens", &self.last_input_tokens)
            .field("last_output_tokens", &self.last_output_tokens)
            .field("context_used", &self.context_used)
            .field("context_window", &self.context_window)
            .field("counters_reset", &self.counters_reset);
        if let Some(cached) = self.cached_input_tokens {
            usage.field("cached_input_tokens", &cached);
        }
        if let Some(cached) = self.last_cached_input_tokens {
            usage.field("last_cached_input_tokens", &cached);
        }
        usage.finish()
    }
}
