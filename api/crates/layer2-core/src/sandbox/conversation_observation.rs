use serde::{Deserialize, Serialize};

pub use cma_sandbox_domain::agent_runtime_metadata::{AgentDescriptionSource, AgentRuntimeMetadata};

pub(super) fn record_task_preview(
    metadata: &mut AgentRuntimeMetadata,
    text: &str,
) -> Option<super::AgentLogKind> {
    if metadata
        .description
        .as_ref()
        .is_some_and(|value| !value.trim().is_empty())
        && (metadata.description_source == Some(AgentDescriptionSource::ProviderTitle)
            || (metadata.description_source == Some(AgentDescriptionSource::PromptPreview)
                && !metadata.description_is_setup_preview))
    {
        return None;
    }
    metadata.description = Some(
        super::AgentTitle::fallback(Some(text.trim()))
            .as_str()
            .to_owned(),
    );
    metadata.description_source = Some(AgentDescriptionSource::PromptPreview);
    metadata.description_is_setup_preview = false;
    Some(super::AgentLogKind::RuntimeMetadataChanged {
        metadata: metadata.clone(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTurnUsage {
    pub turn_sequence: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// A cumulative checkpoint survives runtime replacement and context compaction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentUsageCheckpoint {
    pub conversation_id: String,
    pub source_turn: String,
    pub source_input: u64,
    pub source_output: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub context_used: u64,
    pub context_window: Option<u64>,
    pub current_turn: Option<AgentTurnUsage>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentObservations {
    pub metadata: AgentRuntimeMetadata,
    pub usage: Option<AgentUsageCheckpoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_acceptance: Option<super::task_acceptance::TaskAcceptance>,
}

impl AgentObservations {
    pub fn is_empty(&self) -> bool {
        self.metadata == AgentRuntimeMetadata::default()
            && self.usage.is_none()
            && self.task_acceptance.is_none()
    }
}
