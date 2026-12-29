//! Numbered operation custody and execution budgets.

use std::time::Duration;

use cma_types::operation_keys::DeterministicKeyTree;
use serde::{Deserialize, Serialize};

mod rules;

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum OpExecPhase {
    Executing,
    /// Establish effect finality under the same operation fence before rollback.
    FencingRollback,
}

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

impl ActiveOpLease {
    pub const LEASE_DURATION: Duration = Duration::from_millis(rules::LEASE_MILLIS as u64);
    pub const RENEWAL_INTERVAL: Duration = Duration::from_secs(1);

    /// Build the successor for a new operation. Commit it under the admission
    /// transaction's predecessor status, custody, and fence predicates.
    // formal: core — Install exactly the checked admission fence, expiry and execution deadline. | lease::rules::admission_terms
    pub fn successor(
        previous: Option<&Self>,
        op_id: String,
        op_kind: MajorOpKind,
        owner_member: String,
        admitted_at_ms: i64,
    ) -> Option<Self> {
        let previous = previous.map(|lease| (lease.op_id.as_str(), lease.op_fence));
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
    // formal: core — Replace only the expiry of a successfully renewed incumbent. | lease::rules::renewed_expiry
    pub fn renew(&self, now_ms: i64) -> Option<Self> {
        let lease_until_ms = rules::renewed_expiry(self.lease_until_ms, now_ms)?;
        Some(Self {
            lease_until_ms,
            ..self.clone()
        })
    }

    /// Advance the write fence for proven expiry, death or authorized handoff.
    /// Commit once against the exact incumbent lease and status. Keep the
    /// original deadline even when the successor can only perform cleanup.
    // formal: core — Request custody for the supplied replacement member. | lease::rules::custody_terms
    pub fn take_over(&self, owner_member: String, now_ms: i64) -> Option<Self> {
        self.advance_custody(Some(owner_member), now_ms)
    }

    /// Reacquire expired custody for the same member. Commit once against the
    /// exact incumbent lease and status, including `lease_until_ms <= now_ms`
    /// using the store clock. Advance the fence to invalidate earlier attempts.
    // formal: core — Request expired custody for the incumbent member. | lease::rules::custody_terms
    pub fn reacquire_expired(&self, now_ms: i64) -> Option<Self> {
        self.advance_custody(None, now_ms)
    }

    // formal: core — Install checked custody and retain the operation, original fence, phase and deadline. | lease::rules::custody_terms
    fn advance_custody(&self, replacement: Option<String>, now_ms: i64) -> Option<Self> {
        let (op_fence, lease_until_ms) = rules::custody_terms(
            self.owner_member.as_str(),
            replacement.as_deref(),
            self.op_fence,
            self.lease_until_ms,
            now_ms,
        )?;
        Some(Self {
            op_fence,
            admitted_fence: Some(self.originating_fence()),
            owner_member: replacement.unwrap_or_else(|| self.owner_member.clone()),
            lease_until_ms,
            ..self.clone()
        })
    }

    /// Whether this is `earlier` after zero or more renewals. Renewal moves
    /// only the expiry, and only forward. A holder of an earlier copy uses
    /// this instead of full equality, because background renewal extends
    /// custody while its effects run.
    // formal: core — Check that the entire retained lease identity is unchanged and expiry has not shortened. | lease::rules::same_renewal
    pub fn renews(&self, earlier: &Self) -> bool {
        rules::same_renewal(
            earlier.lease_until_ms,
            self.lease_until_ms,
            earlier.identity(),
            self.identity(),
        )
    }

    // formal: no decision — Project the immutable fields of the retained lease.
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
    // formal: core — Select the admitted fence when present, otherwise the current fence. | lease::rules::origin_fence
    pub fn originating_fence(&self) -> u64 {
        rules::origin_fence(self.admitted_fence, self.op_fence)
    }

    /// Derive the same effect identities across renewal, takeover and replay.
    // formal: core — Use the exact resource and operation IDs with the selected original fence. | lease::rules::origin_fence
    pub fn effect_keys(&self, resource_id: impl Into<String>) -> DeterministicKeyTree {
        DeterministicKeyTree::new(resource_id, &self.op_id, self.originating_fence())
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
