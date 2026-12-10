use serde::{Deserialize, Serialize};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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

impl SandboxStatus {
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
        ) || (!matches!(self, Failed | Retired) && next == Failed)
            || (!matches!(self, Retiring | Retired) && next == Retiring);
        allowed
            .then_some(next)
            .ok_or_else(|| transition_error!("sandbox", self, next))
    }

    pub const fn accepts_work(self) -> bool {
        matches!(self, Self::Active)
    }

    pub const fn name(self) -> &'static str {
        self.as_str()
    }

    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Retired)
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceStatus {
    Preparing,
    Ready,
    Removing,
    Failed,
    Removed,
}

impl WorkspaceStatus {
    pub fn transition(self, next: Self) -> Result<Self, SandboxModelError> {
        let allowed = matches!(
            (self, next),
            (Self::Preparing, Self::Ready | Self::Failed | Self::Removing)
                | (Self::Ready | Self::Failed, Self::Removing)
                | (Self::Removing, Self::Removed | Self::Failed)
        );
        allowed
            .then_some(next)
            .ok_or_else(|| transition_error!("workspace", self, next))
    }

    pub const fn name(self) -> &'static str {
        self.as_str()
    }

    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Removed)
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeStatus {
    Creating,
    Ready,
    Failed,
    Removing,
    Removed,
}

impl WorktreeStatus {
    pub fn transition(self, next: Self) -> Result<Self, SandboxModelError> {
        let allowed = matches!(
            (self, next),
            (Self::Creating, Self::Ready | Self::Failed)
                | (Self::Ready | Self::Failed, Self::Removing)
                | (Self::Removing, Self::Removed)
        );
        allowed
            .then_some(next)
            .ok_or_else(|| transition_error!("worktree", self, next))
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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
    pub const fn is_live(self) -> bool {
        matches!(
            self,
            Self::Starting | Self::Ready | Self::Working | Self::WaitingApproval | Self::Paused
        )
    }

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
        allowed
            .then_some(next)
            .ok_or_else(|| transition_error!("agent", self, next))
    }

    pub const fn name(self) -> &'static str {
        self.as_str()
    }

    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Deleted)
    }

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
