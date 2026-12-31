//! Numbered operation custody and execution budgets.

use std::time::Duration;

use cma_types::operation_keys::DeterministicKeyTree;
use serde::{Deserialize, Serialize};

mod rules;

pub use rules::budget_seconds;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lease_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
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
    // formal: core — Return the operation budget as whole seconds in a Duration. | lease::rules::budget_seconds
    pub const fn hard_deadline(self) -> Duration {
        Duration::from_secs(rules::budget_seconds(self))
    }
}

pub use crate::OpExecPhase;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ActiveOpLease {
    pub op_id: String,
    pub op_kind: MajorOpKind,
    pub op_fence: u64,
    /// Original fence for effect keys. It is recorded on the first takeover.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    admitted_fence: Option<u64>,
    pub owner_member: String,
    pub lease_until_ms: i64,
    pub deadline_at_ms: i64,
    pub phase: OpExecPhase,
}

/// Borrow the persisted custody fields without exposing the raw origin.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LeaseObservation<'a> {
    pub id: &'a str,
    pub kind: MajorOpKind,
    pub fence: u64,
    pub owner: &'a str,
    pub until_ms: i64,
    pub deadline_ms: i64,
    pub phase: OpExecPhase,
    pub origin: u64,
}

/// A removal identity decoded from this Workspace's operation ID.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RemovalIdentity {
    Revision(u64),
    PredecessorFence(u64),
}

/// Rule — Interpret only the two removal tags, with canonical positive decimal suffixes.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures removal_parts_result(tag, suffix, decimal, result),
))]
pub fn removal_parts(tag: &str, suffix: &[u8], decimal: Option<u64>) -> Option<RemovalIdentity> {
    let first = suffix.first()?;
    if *first == b'0' || *first == b'+' {
        return None;
    }
    let number = decimal?;
    if tag == "remove" {
        Some(RemovalIdentity::Revision(number))
    } else if tag == "remove-after" {
        Some(RemovalIdentity::PredecessorFence(number))
    } else {
        None
    }
}

/// Rule — A removal must belong to this Workspace revision or trace to the exact originating fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures valid_removal_rule(status, revision, lease, identity, result)))]
pub fn valid_removal(
    status: crate::status::WorkspaceStatus,
    revision: u64,
    lease: &ActiveOpLease,
    identity: Option<RemovalIdentity>,
) -> bool {
    let custody = lease.observe();
    if !matches!(status, crate::status::WorkspaceStatus::Removing)
        || !matches!(custody.kind, MajorOpKind::RemoveWorkspace)
        || custody.owner.is_empty()
        || custody.origin == 0
        || custody.origin > custody.fence
    {
        return false;
    }
    match identity {
        Some(RemovalIdentity::Revision(admitted)) => admitted <= revision,
        Some(RemovalIdentity::PredecessorFence(previous)) => {
            previous.checked_add(1) == Some(custody.origin)
        }
        None => false,
    }
}

impl ActiveOpLease {
    pub const LEASE_DURATION: Duration = Duration::from_millis(rules::LEASE_MILLIS as u64);
    pub const RENEWAL_INTERVAL: Duration = Duration::from_secs(1);

    /// Derive the same effect identities across renewal, takeover and replay.
    // formal: core — Use the exact resource and operation IDs with the selected original fence. | lease::rules::origin_fence
    pub fn effect_keys(&self, resource_id: impl Into<String>) -> DeterministicKeyTree {
        DeterministicKeyTree::new(resource_id, &self.op_id, self.originating_fence())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl ActiveOpLease {
    /// Compare exact incumbent custody, including the stored optional admitted fence.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_lease_equality_rule(self, other, result)))]
    pub fn same_retained_custody(&self, other: &Self) -> bool {
        self.lease_until_ms == other.lease_until_ms && self.renews(other)
    }

    /// Copy the exact retained custody, including the raw admitted fence.
    #[cfg_attr(verus_keep_ghost, verus_spec(copied => ensures exact_lease_copy_rule(self, &copied)))]
    pub fn copy_exact(&self) -> Self {
        Self {
            op_id: self.op_id.clone(),
            op_kind: self.op_kind,
            op_fence: self.op_fence,
            admitted_fence: self.admitted_fence,
            owner_member: self.owner_member.clone(),
            lease_until_ms: self.lease_until_ms,
            deadline_at_ms: self.deadline_at_ms,
            phase: self.phase,
        }
    }

    /// Reconstruct the numbered admission from the original five-second expiry.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_admission_matches_rule(previous, self, kind, result)))]
    pub fn matches_admission(&self, previous: Option<&Self>, kind: MajorOpKind) -> bool {
        let Some(admitted_at) = self.lease_until_ms.checked_sub(rules::LEASE_MILLIS) else {
            return false;
        };
        if admitted_at < 0 {
            return false;
        }
        match Self::successor(
            previous,
            self.op_id.clone(),
            kind,
            self.owner_member.clone(),
            admitted_at,
        ) {
            None => false,
            Some(expected) => expected.same_retained_custody(self),
        }
    }

    /// Build the successor for a new operation. Commit it under the admission
    /// transaction's predecessor status, custody, and fence predicates.
    // Rule — Admit the next numbered operation with its exact identity, deadline, and initial executing phase.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_successor_rule(previous, op_id@, op_kind, owner_member@, admitted_at_ms, result)))]
    pub fn successor(
        previous: Option<&Self>,
        op_id: String,
        op_kind: MajorOpKind,
        owner_member: String,
        admitted_at_ms: i64,
    ) -> Option<Self> {
        let previous = previous.map(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: (&str, u64) => ensures result.0@ == lease.op_id@, result.1 == lease.op_fence))]
            |lease| (lease.op_id.as_str(), lease.op_fence),
        );
        let (op_fence, lease_until_ms, deadline_at_ms) = rules::admission_terms(
            previous,
            op_id.as_str(),
            op_kind,
            owner_member.as_str(),
            admitted_at_ms,
        )?;
        Some(Self {
            op_id,
            op_kind,
            op_fence,
            admitted_fence: None,
            owner_member,
            lease_until_ms,
            deadline_at_ms,
            phase: OpExecPhase::Executing,
        })
    }

    /// Renew the exact incumbent lease. Commit with the incumbent, operation,
    /// status, fence and live expiry predicates in the same transaction.
    // Rule — Renew only live custody without shortening its expiry or changing any retained operation field.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_renew_rule(self, now_ms, result)))]
    pub fn renew(&self, now_ms: i64) -> Option<Self> {
        let lease_until_ms = rules::renewed_expiry(self.lease_until_ms, now_ms)?;
        Some(Self {
            op_id: self.op_id.clone(),
            op_kind: self.op_kind,
            op_fence: self.op_fence,
            admitted_fence: self.admitted_fence,
            owner_member: self.owner_member.clone(),
            lease_until_ms,
            deadline_at_ms: self.deadline_at_ms,
            phase: self.phase,
        })
    }

    /// Advance the write fence for proven expiry, death or authorized handoff.
    /// Commit once against the exact incumbent lease and status. Keep the
    /// original deadline even when the successor can only perform cleanup.
    // Rule — Establish successor custody for the supplied distinct replacement member.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_takeover_rule(self, owner_member@, now_ms, result)))]
    pub fn take_over(&self, owner_member: String, now_ms: i64) -> Option<Self> {
        self.advance_custody(Some(owner_member), now_ms)
    }

    /// Reacquire expired custody for the same member. Commit once against the
    /// exact incumbent lease and status, including `lease_until_ms <= now_ms`
    /// using the store clock. Advance the fence to invalidate earlier attempts.
    // Rule — Reacquire only the expired incumbent's custody, advancing its fence.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_reacquire_rule(self, now_ms, result)))]
    pub fn reacquire_expired(&self, now_ms: i64) -> Option<Self> {
        self.advance_custody(None, now_ms)
    }

    // Rule — Install checked custody and retain the original fence, operation, phase and deadline.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_custody_rule(self, replacement_text(replacement), now_ms, result)))]
    fn advance_custody(&self, replacement: Option<String>, now_ms: i64) -> Option<Self> {
        #[expect(clippy::manual_map, reason = "Verus cannot verify Option::as_deref")]
        let replacement_name = match replacement.as_ref() {
            Some(name) => Some(name.as_str()),
            None => None,
        };
        let (op_fence, lease_until_ms) = rules::custody_terms(
            self.owner_member.as_str(),
            replacement_name,
            self.op_fence,
            self.lease_until_ms,
            now_ms,
        )?;
        let owner_member = match replacement {
            Some(member) => member,
            None => self.owner_member.clone(),
        };
        Some(Self {
            op_id: self.op_id.clone(),
            op_kind: self.op_kind,
            op_fence,
            admitted_fence: Some(self.originating_fence()),
            owner_member,
            lease_until_ms,
            deadline_at_ms: self.deadline_at_ms,
            phase: self.phase,
        })
    }

    /// Whether this is `earlier` after zero or more renewals. Renewal moves
    /// only the expiry, and only forward. A holder of an earlier copy uses
    /// this instead of full equality, because background renewal extends
    /// custody while its effects run.
    // Rule — Check that every retained identity field is unchanged and expiry has not shortened.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_renews_rule(earlier, self, result)))]
    pub fn renews(&self, earlier: &Self) -> bool {
        rules::same_renewal(
            earlier.lease_until_ms,
            self.lease_until_ms,
            earlier.identity(),
            self.identity(),
        )
    }

    /// Confirm the original operation's transition from execution to rollback.
    // Rule — Rollback confirmation retains all stored operation fields except the phase and a nondecreasing lease expiry.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_rollback_confirmation_rule(earlier, self, result)))]
    pub fn confirms_rollback_of(&self, earlier: &Self) -> bool {
        if !matches!(earlier.phase, OpExecPhase::Executing)
            || !matches!(self.phase, OpExecPhase::FencingRollback)
        {
            return false;
        }
        let mut expected = earlier.identity();
        expected.6 = OpExecPhase::FencingRollback;
        rules::same_renewal(
            earlier.lease_until_ms,
            self.lease_until_ms,
            expected,
            self.identity(),
        )
    }

    /// Rule — Project the exact custody fields read by the claim planner.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_observation_rule(self, result)))]
    pub fn observe(&self) -> LeaseObservation<'_> {
        LeaseObservation {
            id: self.op_id.as_str(),
            kind: self.op_kind,
            fence: self.op_fence,
            owner: self.owner_member.as_str(),
            until_ms: self.lease_until_ms,
            deadline_ms: self.deadline_at_ms,
            phase: self.phase,
            origin: self.originating_fence(),
        }
    }

    // Rule — Read the seven immutable fields of the stored numbered operation.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_identity_rule(self, result)))]
    fn identity(&self) -> rules::LeaseIdentity<'_> {
        (
            self.op_id.as_str(),
            self.op_kind,
            self.op_fence,
            self.admitted_fence,
            self.owner_member.as_str(),
            self.deadline_at_ms,
            self.phase,
        )
    }

    /// The fence recorded when the operation originally acquired custody.
    // Rule — Select the original admitted fence if present, otherwise the current fence.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_origin_rule(self, result)))]
    pub fn originating_fence(&self) -> u64 {
        rules::origin_fence(self.admitted_fence, self.op_fence)
    }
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
