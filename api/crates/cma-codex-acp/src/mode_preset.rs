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
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mode_id_rule(id, result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn from_id(id: &str) -> Option<Self> {
        if id == "read-only" {
            Some(Self::ReadOnly)
        } else if id == "auto" {
            Some(Self::Auto)
        } else if id == "full-access" {
            Some(Self::FullAccess)
        } else if id == "agent-full-access" {
            Some(Self::AgentFullAccess)
        } else {
            None
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mode_id_format_rule(self, result)))]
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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures default_mode_rule(approval, sandbox, result)))]
pub fn mode_from_native_policy(approval: &str, sandbox: &str) -> ModePreset {
    if sandbox == "readOnly" || sandbox == "read-only" {
        return ModePreset::ReadOnly;
    }
    if sandbox == "dangerFullAccess" || sandbox == "danger-full-access" {
        if approval == "never" {
            return ModePreset::AgentFullAccess;
        }
        if approval == "on-failure" {
            return ModePreset::FullAccess;
        }
    }
    ModePreset::Auto
}
