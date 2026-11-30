use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MajorOpKind {
    ClaimPreparedSandbox,
    ProvisionSandbox,
    CreateWorkspace,
    RemoveWorkspace,
    StartAgent,
    Turn,
    StopAgent,
    RestartAgent,
    DeleteAgent,
    PauseSandbox,
    ReviveSandbox,
    UpdateSandboxImage,
    RetireSandbox,
}

impl MajorOpKind {
    /// The execution budget for an admitted operation. A turn's budget covers
    /// control work such as interrupting a response.
    pub const fn hard_deadline(self) -> Duration {
        let seconds = match self {
            Self::ClaimPreparedSandbox => 30,
            Self::ProvisionSandbox => 120,
            Self::CreateWorkspace | Self::RemoveWorkspace => 180,
            Self::StartAgent => 60,
            Self::Turn => 5,
            Self::StopAgent | Self::RestartAgent | Self::DeleteAgent => 45,
            Self::PauseSandbox => 30,
            Self::ReviveSandbox => 90,
            Self::UpdateSandboxImage => 120,
            // The attempt can expire while durable cleanup continues to be owed.
            Self::RetireSandbox => 30,
        };
        Duration::from_secs(seconds)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpExecPhase {
    Executing,
    /// Establish effect finality under the same operation fence before rollback.
    FencingRollback,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveOpLease {
    pub op_id: String,
    pub op_kind: MajorOpKind,
    pub op_fence: u64,
    pub owner_member: String,
    pub lease_until_ms: i64,
    pub deadline_at_ms: i64,
    pub phase: OpExecPhase,
}

impl ActiveOpLease {
    pub const LEASE_DURATION: Duration = Duration::from_secs(5);
}
