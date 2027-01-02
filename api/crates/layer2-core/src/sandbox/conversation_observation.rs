use serde::{Deserialize, Serialize};

pub use layer3_adapter::ConversationDescriptionSource as AgentDescriptionSource;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRuntimeMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_directory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description_source: Option<AgentDescriptionSource>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub description_is_setup_preview: bool,
}

impl AgentRuntimeMetadata {
    pub(super) fn record_task_preview(&mut self, text: &str) -> Option<super::AgentLogKind> {
        if self
            .description
            .as_ref()
            .is_some_and(|value| !value.trim().is_empty())
            && (self.description_source == Some(AgentDescriptionSource::ProviderTitle)
                || (self.description_source == Some(AgentDescriptionSource::PromptPreview)
                    && !self.description_is_setup_preview))
        {
            return None;
        }
        self.description = Some(
            super::AgentTitle::fallback(Some(text.trim()))
                .as_str()
                .to_owned(),
        );
        self.description_source = Some(AgentDescriptionSource::PromptPreview);
        self.description_is_setup_preview = false;
        Some(super::AgentLogKind::RuntimeMetadataChanged {
            metadata: self.clone(),
        })
    }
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
    // formal: no decision — Pass the original observation slots to cma_sandbox_domain::agent_observations::agent_observations_empty.
    pub fn is_empty(&self) -> bool {
        let Self {
            metadata,
            usage,
            task_acceptance,
        } = self;
        let AgentRuntimeMetadata {
            working_directory,
            description,
            description_source,
            description_is_setup_preview,
        } = metadata;
        cma_sandbox_domain::agent_observations::agent_observations_empty(
            working_directory.as_ref(),
            description.as_ref(),
            description_source.as_ref(),
            *description_is_setup_preview,
            usage.as_ref(),
            task_acceptance.as_ref(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observations_require_exactly_default_metadata_and_no_records() {
        let empty = AgentObservations::default();
        assert!(empty.is_empty());

        let metadata_changes = [
            AgentRuntimeMetadata {
                working_directory: Some(String::new()),
                ..Default::default()
            },
            AgentRuntimeMetadata {
                description: Some(String::new()),
                ..Default::default()
            },
            AgentRuntimeMetadata {
                description_source: Some(AgentDescriptionSource::PromptPreview),
                ..Default::default()
            },
            AgentRuntimeMetadata {
                description_is_setup_preview: true,
                ..Default::default()
            },
        ];
        for metadata in metadata_changes {
            let observed = AgentObservations {
                metadata,
                ..empty.clone()
            };
            assert!(!observed.is_empty());
        }

        let usage = AgentObservations {
            usage: Some(AgentUsageCheckpoint::default()),
            ..empty.clone()
        };
        assert!(!usage.is_empty());

        let task: super::super::task_acceptance::TaskAcceptance =
            serde_json::from_value(serde_json::json!({
                "version": 1,
                "task_id": "test-task",
                "turn_sequence": 3,
                "verdict": {"status": "in_progress"},
                "requirements": [],
                "completed_steps": [],
                "deliveries": {},
                "history_incomplete": false,
            }))
            .unwrap();
        assert!(!AgentObservations {
            task_acceptance: Some(task),
            ..empty
        }
        .is_empty());
    }
}
