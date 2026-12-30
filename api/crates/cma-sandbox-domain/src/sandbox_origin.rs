use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SandboxOrigin {
    Manual,
    Trigger { launch_id: String },
    Lifecycle { operation_id: String },
}

impl SandboxOrigin {
    /// Stable admission namespace and identity; manual requests have no replay origin.
    pub fn replay_key(&self) -> Option<(&'static str, &str)> {
        match self {
            Self::Manual => None,
            Self::Trigger { launch_id } => Some(("trigger", launch_id)),
            Self::Lifecycle { operation_id } => Some(("lifecycle", operation_id)),
        }
    }
}
