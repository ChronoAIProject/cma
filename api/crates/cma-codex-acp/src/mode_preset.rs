use serde_json::{json, Value};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mode_preset_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModePreset {
    ReadOnly,
    Auto,
    FullAccess,
    AgentFullAccess,
}

impl ModePreset {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "read-only" => Some(Self::ReadOnly),
            "auto" => Some(Self::Auto),
            "full-access" => Some(Self::FullAccess),
            "agent-full-access" => Some(Self::AgentFullAccess),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Auto => "auto",
            Self::FullAccess => "full-access",
            Self::AgentFullAccess => "agent-full-access",
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_policy_rule(self, result)))]
    pub fn approval_policy(self) -> &'static str {
        match self {
            Self::ReadOnly => "on-request",
            Self::Auto => "on-request",
            Self::FullAccess => "on-failure",
            Self::AgentFullAccess => "never",
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_mode_rule(self, result)))]
    pub fn sandbox_mode(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Auto => "workspace-write",
            Self::FullAccess | Self::AgentFullAccess => "danger-full-access",
        }
    }

    pub fn sandbox_policy(self) -> Value {
        match self {
            Self::ReadOnly => json!({ "type": "readOnly" }),
            Self::Auto => json!({ "type": "workspaceWrite" }),
            Self::FullAccess | Self::AgentFullAccess => json!({ "type": "dangerFullAccess" }),
        }
    }
}
