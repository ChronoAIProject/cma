use serde::{Deserialize, Serialize};

use super::SandboxModelError;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPreferences {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub revision: u64,
}

impl AgentPreferences {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if self
            .title
            .as_deref()
            .is_some_and(|title| !valid_title(title))
        {
            return Err(SandboxModelError::invalid_value("agent.preferences.title"));
        }
        Ok(())
    }
}

pub(super) fn valid_title(title: &str) -> bool {
    !title.is_empty()
        && title.trim() == title
        && title.chars().count() <= 64
        && !title.chars().any(char::is_control)
}
