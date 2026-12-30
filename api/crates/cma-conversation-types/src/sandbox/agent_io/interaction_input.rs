use serde::{Deserialize, Serialize};

use super::{AgentContent, ExternalEventContext};
use crate::sandbox::task_acceptance::TaskAcceptanceIntent;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentInput {
    pub content: Vec<AgentContent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_acceptance: Option<TaskAcceptanceIntent>,
}

impl AgentInput {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![AgentContent::Text { text: text.into() }],
            task_acceptance: None,
        }
    }

    pub fn external_event(&self) -> Option<&ExternalEventContext> {
        self.content.iter().find_map(|item| match item {
            AgentContent::ExternalEvent { context } => Some(context),
            _ => None,
        })
    }
}
