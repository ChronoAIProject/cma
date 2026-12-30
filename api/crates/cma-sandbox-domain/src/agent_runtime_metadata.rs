use serde::{Deserialize, Serialize};

pub use cma_sandbox_contract::conversation_observation::ConversationDescriptionSource as AgentDescriptionSource;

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
