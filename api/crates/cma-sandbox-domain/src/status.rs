use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("status_spec.rs");

use super::SandboxModelError;

macro_rules! transition_error {
    ($resource:literal, $from:expr, $to:expr) => {
        SandboxModelError::InvalidTransition {
            resource: $resource,
            from: $from.name(),
            to: $to.name(),
        }
    };
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxStatus {
    Provisioning,
    Active,
    Pausing,
    Paused,
    Reviving,
    Rotating,
    Retiring,
    Failed,
    Retired,
}

/// Reads the stored forms of a status. Its variants stand in the order of `SandboxStatus`.
#[derive(Deserialize)]
#[serde(rename = "SandboxStatus", rename_all = "snake_case")]
enum StoredSandboxStatus {
    Provisioning,
    Active,
    Pausing,
    Paused,
    Reviving,
    Rotating,
    Retiring,
    Failed,
    Retired,
}

impl Serialize for SandboxStatus {
    // formal: core — Write the stored tag of the status with its place in the order. | Serde | A text format writes the tag. | status::SandboxStatus::as_str
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_unit_variant("SandboxStatus", *self as u32, self.as_str())
    }
}

impl<'de> Deserialize<'de> for SandboxStatus {
    // formal: core — Read the stored form and give the status at its place in the order. | Serde | The derived reader accepts the tag or the place and words every refusal. | status::stored_sandbox_status
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let place = StoredSandboxStatus::deserialize(deserializer)? as u32;
        stored_sandbox_status(place)
            .ok_or_else(|| serde::de::Error::custom("unknown Sandbox status place"))
    }
}

/// Rule — Give the Sandbox status at its place in the stored order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_status_at_place(place, result)))]
pub const fn stored_sandbox_status(place: u32) -> Option<SandboxStatus> {
    match place {
        0 => Some(SandboxStatus::Provisioning),
        1 => Some(SandboxStatus::Active),
        2 => Some(SandboxStatus::Pausing),
        3 => Some(SandboxStatus::Paused),
        4 => Some(SandboxStatus::Reviving),
        5 => Some(SandboxStatus::Rotating),
        6 => Some(SandboxStatus::Retiring),
        7 => Some(SandboxStatus::Failed),
        8 => Some(SandboxStatus::Retired),
        _ => None,
    }
}

impl SandboxStatus {
    /// Rule — Keep the requested Sandbox status on allowed edges and return the exact typed refusal on other edges.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_transition_result(self, next, result)))]
    pub fn transition(self, next: Self) -> Result<Self, SandboxModelError> {
        use SandboxStatus::*;

        let allowed = matches!(
            (self, next),
            (Provisioning, Active | Reviving)
                | (Active, Pausing | Reviving | Rotating)
                | (Pausing, Paused | Active | Reviving)
                | (Paused, Reviving)
                | (Reviving | Rotating, Active | Pausing | Paused)
                | (Retiring, Retired)
        ) || (!matches!(self, Failed | Retired) && matches!(next, Failed))
            || (!matches!(self, Retiring | Retired) && matches!(next, Retiring));
        if allowed {
            Ok(next)
        } else {
            Err(transition_error!("sandbox", self, next))
        }
    }

    /// Rule — Only an Active Sandbox accepts work.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_accepts_work(self, result)))]
    pub const fn accepts_work(self) -> bool {
        matches!(self, Self::Active)
    }

    /// Rule — Return the Sandbox status tag through the historical name method.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_status_name(self, result)))]
    pub const fn name(self) -> &'static str {
        self.as_str()
    }

    /// Rule — Only a Retired Sandbox is terminal.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_terminal(self, result)))]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Retired)
    }

    /// Rule — Return the exact stored Sandbox status tag.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_status_tag(self, result)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Provisioning => "provisioning",
            Self::Active => "active",
            Self::Pausing => "pausing",
            Self::Paused => "paused",
            Self::Reviving => "reviving",
            Self::Rotating => "rotating",
            Self::Retiring => "retiring",
            Self::Failed => "failed",
            Self::Retired => "retired",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum WorkspaceStatus {
    Preparing,
    Ready,
    Removing,
    Failed,
    Removed,
}

impl WorkspaceStatus {
    /// Rule — Keep the requested Workspace status on allowed edges and return the exact typed refusal on other edges.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_transition_result(self, next, result)))]
    pub fn transition(self, next: Self) -> Result<Self, SandboxModelError> {
        let allowed = matches!(
            (self, next),
            (Self::Preparing, Self::Ready | Self::Failed | Self::Removing)
                | (Self::Ready | Self::Failed, Self::Removing)
                | (Self::Removing, Self::Removed | Self::Failed)
        );
        if allowed {
            Ok(next)
        } else {
            Err(transition_error!("workspace", self, next))
        }
    }

    /// Rule — Return the Workspace status tag through the historical name method.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_status_name(self, result)))]
    pub const fn name(self) -> &'static str {
        self.as_str()
    }

    /// Rule — Only a Removed Workspace is terminal.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_terminal(self, result)))]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Removed)
    }

    /// Rule — Return the exact stored Workspace status tag.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_status_tag(self, result)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Ready => "ready",
            Self::Removing => "removing",
            Self::Failed => "failed",
            Self::Removed => "removed",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum WorktreeStatus {
    Creating,
    Ready,
    Failed,
    Removing,
    Removed,
}

impl WorktreeStatus {
    /// Rule — Keep the requested Worktree status on allowed edges and return the exact typed refusal on other edges.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_transition_result(self, next, result)))]
    pub fn transition(self, next: Self) -> Result<Self, SandboxModelError> {
        let allowed = matches!(
            (self, next),
            (Self::Creating, Self::Ready | Self::Failed)
                | (Self::Ready | Self::Failed, Self::Removing)
                | (Self::Removing, Self::Removed)
        );
        if allowed {
            Ok(next)
        } else {
            Err(transition_error!("worktree", self, next))
        }
    }

    /// Rule — Return the exact stored Worktree status tag.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_status_name(self, result)))]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Creating => "creating",
            Self::Ready => "ready",
            Self::Failed => "failed",
            Self::Removing => "removing",
            Self::Removed => "removed",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentStatus {
    Starting,
    Ready,
    Working,
    WaitingApproval,
    Paused,
    Stopping,
    Stopped,
    Restarting,
    Deleting,
    Failed,
    Deleted,
}

impl AgentStatus {
    /// Rule — Starting, ready, working, approval-waiting, and paused Agents are live.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_live(self, result)))]
    pub const fn is_live(self) -> bool {
        matches!(
            self,
            Self::Starting | Self::Ready | Self::Working | Self::WaitingApproval | Self::Paused
        )
    }

    /// Rule — Keep the requested Agent status on allowed edges and return the exact typed refusal on other edges.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_transition_result(self, next, result)))]
    pub fn transition(self, next: Self) -> Result<Self, SandboxModelError> {
        use AgentStatus::*;

        let allowed = matches!(
            (self, next),
            (Starting, Ready | Failed | Deleting)
                | (Ready, Working | Paused)
                | (Working, Ready | WaitingApproval | Paused)
                | (WaitingApproval, Working | Ready | Paused)
                | (Paused, Ready | Deleting)
                | (Stopping, Stopped | Deleting)
                | (Stopped, Restarting | Deleting | Deleted)
                | (Restarting, Ready | Stopped | Deleting)
                | (Failed, Deleting | Deleted)
                | (Deleting, Deleted)
        ) || (self.is_live() && matches!(next, Stopping | Stopped));
        if allowed {
            Ok(next)
        } else {
            Err(transition_error!("agent", self, next))
        }
    }

    /// Rule — Return the Agent status tag through the historical name method.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_status_name(self, result)))]
    pub const fn name(self) -> &'static str {
        self.as_str()
    }

    /// Rule — Only a Deleted Agent is terminal.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_terminal(self, result)))]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Deleted)
    }

    /// Rule — Return the exact stored Agent status tag.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_status_tag(self, result)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Working => "working",
            Self::WaitingApproval => "waiting_approval",
            Self::Paused => "paused",
            Self::Stopping => "stopping",
            Self::Stopped => "stopped",
            Self::Restarting => "restarting",
            Self::Deleting => "deleting",
            Self::Failed => "failed",
            Self::Deleted => "deleted",
        }
    }
}

/// Exclusion values for guarded writes. Failed resources can still be cleaned up.
pub const TERMINAL_STATUS_NAMES: [&str; 3] = [
    SandboxStatus::Retired.as_str(),
    AgentStatus::Deleted.as_str(),
    WorkspaceStatus::Removed.as_str(),
];

impl SandboxStatus {
    /// Rule — Return the exact runtime update refusal for each blocked status.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_update_refusal(self, result)))]
    pub fn runtime_update_blocked_reason(self) -> Option<&'static str> {
        Some(match self {
        Self::Provisioning => "Runtime updates are unavailable while the Sandbox is provisioning.",
        Self::Pausing => "Runtime updates are unavailable while the Sandbox is pausing.",
        Self::Reviving => "Runtime updates are unavailable while the Sandbox is resuming.",
        Self::Rotating => "Runtime updates are unavailable during Sandbox runtime rotation.",
        Self::Failed => "Runtime updates are blocked by the Sandbox failure. Open Technical details for the reported failure.",
        Self::Retiring => "The Sandbox is retiring. Runtime updates are unavailable.",
        Self::Retired => "The Sandbox is retired. Runtime updates are unavailable.",
        Self::Active | Self::Paused => return None,
    })
    }
}
