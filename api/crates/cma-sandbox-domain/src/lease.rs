use std::time::Duration;

use serde::{Deserialize, Serialize};

use cma_types::operation_keys::DeterministicKeyTree;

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
            // Each path can require both fresh node placement and a container start.
            Self::ProvisionSandbox | Self::UpdateSandboxImage => 120,
            // A cold revival can spend 420s starting the pinned image before it
            // can verify the retained home and reopen the original conversations.
            Self::ReviveSandbox => 480,
            Self::CreateWorkspace | Self::RemoveWorkspace => 180,
            Self::StartAgent => 60,
            Self::Turn => 5,
            Self::StopAgent | Self::RestartAgent | Self::DeleteAgent => 45,
            Self::PauseSandbox => 30,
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
    /// Original fence for effect keys. It is recorded on the first takeover.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    admitted_fence: Option<u64>,
    pub owner_member: String,
    pub lease_until_ms: i64,
    pub deadline_at_ms: i64,
    pub phase: OpExecPhase,
}

impl ActiveOpLease {
    pub const LEASE_DURATION: Duration = Duration::from_secs(5);
    pub const RENEWAL_INTERVAL: Duration = Duration::from_secs(1);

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
        let op_fence = next_fence(previous.map_or(0, |lease| lease.op_fence))?;
        let budget_ms = i64::try_from(op_kind.hard_deadline().as_millis()).ok()?;
        Some(Self {
            op_id,
            op_kind,
            op_fence,
            admitted_fence: None,
            owner_member,
            lease_until_ms: Self::lease_expiry(admitted_at_ms)?,
            deadline_at_ms: admitted_at_ms.checked_add(budget_ms)?,
            phase: OpExecPhase::Executing,
        })
    }

    /// Renew the exact incumbent lease. Commit with the incumbent, operation,
    /// status, fence and live expiry predicates in the same transaction.
    pub fn renew(&self, now_ms: i64) -> Option<Self> {
        let lease_until_ms = Self::lease_expiry(now_ms)?;
        if now_ms >= self.lease_until_ms || lease_until_ms < self.lease_until_ms {
            return None;
        }
        Some(Self {
            lease_until_ms,
            ..self.clone()
        })
    }

    /// Advance the write fence for proven expiry, death or authorized handoff.
    /// Commit once against the exact incumbent lease and status. Keep the
    /// original deadline even when the successor can only perform cleanup.
    pub fn take_over(&self, owner_member: String, now_ms: i64) -> Option<Self> {
        if owner_member.is_empty() || owner_member == self.owner_member {
            return None;
        }
        self.advance_custody(owner_member, now_ms)
    }

    /// Reacquire expired custody for the same member. Commit once against the
    /// exact incumbent lease and status, including `lease_until_ms <= now_ms`
    /// using the store clock. Advance the fence to invalidate earlier attempts.
    pub fn reacquire_expired(&self, now_ms: i64) -> Option<Self> {
        if now_ms < self.lease_until_ms || self.owner_member.is_empty() {
            return None;
        }
        self.advance_custody(self.owner_member.clone(), now_ms)
    }

    fn advance_custody(&self, owner_member: String, now_ms: i64) -> Option<Self> {
        Some(Self {
            op_fence: next_fence(self.op_fence)?,
            admitted_fence: Some(self.originating_fence()),
            owner_member,
            lease_until_ms: Self::lease_expiry(now_ms)?,
            ..self.clone()
        })
    }

    /// Whether this is `earlier` after zero or more renewals. Renewal moves
    /// only the expiry, and only forward. A holder of an earlier copy uses
    /// this instead of full equality, because background renewal extends
    /// custody while its effects run.
    pub fn renews(&self, earlier: &Self) -> bool {
        self.lease_until_ms >= earlier.lease_until_ms
            && *self
                == Self {
                    lease_until_ms: self.lease_until_ms,
                    ..earlier.clone()
                }
    }

    /// The fence recorded when the operation originally acquired custody.
    pub fn originating_fence(&self) -> u64 {
        self.admitted_fence.unwrap_or(self.op_fence)
    }

    /// Derive the same effect identities across renewal, takeover and replay.
    pub fn effect_keys(&self, resource_id: impl Into<String>) -> DeterministicKeyTree {
        DeterministicKeyTree::new(resource_id, &self.op_id, self.originating_fence())
    }

    fn lease_expiry(now_ms: i64) -> Option<i64> {
        let lease_ms = i64::try_from(Self::LEASE_DURATION.as_millis()).ok()?;
        now_ms.checked_add(lease_ms)
    }
}

fn next_fence(previous: u64) -> Option<u64> {
    // The durable fence is stored as a signed integer.
    let next = i64::try_from(previous).ok()?.checked_add(1)?;
    u64::try_from(next).ok()
}

#[cfg(test)]
#[test]
fn stored_lease_fields_are_exhaustive_across_takeover() {
    // The store tests exercise the BSON codec. Keep this literal here so it
    // also catches new skipped or defaulted fields beside private admitted_fence.
    let original = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::ReviveSandbox,
        "first".into(),
        100,
    )
    .unwrap();
    assert_eq!(original.admitted_fence, None);
    assert_eq!(
        original.take_over("second".into(), 6100).unwrap(),
        ActiveOpLease {
            op_id: "operation".into(),
            op_kind: MajorOpKind::ReviveSandbox,
            op_fence: 2,
            admitted_fence: Some(1),
            owner_member: "second".into(),
            lease_until_ms: 11100,
            deadline_at_ms: 480100,
            phase: OpExecPhase::Executing,
        }
    );
}
