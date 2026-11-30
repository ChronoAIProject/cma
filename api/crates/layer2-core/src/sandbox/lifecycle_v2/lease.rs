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

    /// Build the successor for a new operation. Commit it under the admission
    /// transaction's predecessor status, custody, and fence predicates.
    pub fn successor(
        previous: Option<&Self>,
        op_id: String,
        op_kind: MajorOpKind,
        owner_member: String,
        admitted_at_ms: i64,
    ) -> Option<Self> {
        if op_id.is_empty()
            || owner_member.is_empty()
            || previous.is_some_and(|lease| lease.op_id == op_id)
        {
            return None;
        }
        let op_fence = previous.map_or(0, |lease| lease.op_fence).checked_add(1)?;
        // The durable fence is stored as a signed integer.
        i64::try_from(op_fence).ok()?;
        let lease_ms = i64::try_from(Self::LEASE_DURATION.as_millis()).ok()?;
        let budget_ms = i64::try_from(op_kind.hard_deadline().as_millis()).ok()?;
        Some(Self {
            op_id,
            op_kind,
            op_fence,
            owner_member,
            lease_until_ms: admitted_at_ms.checked_add(lease_ms)?,
            deadline_at_ms: admitted_at_ms.checked_add(budget_ms)?,
            phase: OpExecPhase::Executing,
        })
    }

    /// Prepare the same operation for a renewal or authorized ownership
    /// transfer. The store must verify the existing lease and custody before
    /// committing the change. An expired deadline still permits fenced cleanup.
    pub fn with_custody(&self, owner_member: String, now_ms: i64) -> Option<Self> {
        if owner_member.is_empty() {
            return None;
        }
        let lease_ms = i64::try_from(Self::LEASE_DURATION.as_millis()).ok()?;
        Some(Self {
            owner_member,
            lease_until_ms: now_ms.checked_add(lease_ms)?,
            ..self.clone()
        })
    }
}
