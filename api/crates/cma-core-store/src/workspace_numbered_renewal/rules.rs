//! Original numbered Workspace custody coordinates used by the Mongo guards.

#[cfg(verus_keep_ghost)]
use crate::work_claim_authority::rules::{
    above, at_least, or_default, same_value, server_time_passes, server_time_rule, ServerTimeTest,
    StoredValue,
};
use crate::work_claim_authority::rules::{server_time_test, StoredTime};
#[cfg(verus_keep_ghost)]
use crate::work_lease_renewal::rules::choose_time;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimFenceFields {
    pub current: &'static str,
    pub claimed_current: &'static str,
    pub admitted: &'static str,
    pub claimed_admitted: &'static str,
    pub origin: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures numbered_claim_fence_rule(fields)))]
pub fn claim_fence_fields() -> ClaimFenceFields {
    ClaimFenceFields {
        current: "$op_lease.op_fence",
        claimed_current: "$workspace_operation_claim.op_fence",
        admitted: "$op_lease.admitted_fence",
        claimed_admitted: "$workspace_operation_claim.admitted_fence",
        origin: "$workspace_operation_claim.originating_fence",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceClaimLabels {
    pub creating: (&'static str, &'static str),
    pub removing: (&'static str, &'static str),
    pub phases: [&'static str; 2],
}

#[cfg_attr(verus_keep_ghost, verus_spec(labels => ensures numbered_claim_labels_rule(labels)))]
pub fn claim_labels() -> WorkspaceClaimLabels {
    WorkspaceClaimLabels {
        creating: ("preparing", "create_workspace"),
        removing: ("removing", "remove_workspace"),
        phases: ["executing", "fencing_rollback"],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LiveClaimFields {
    pub fences: (&'static str, &'static str),
    pub holders: (&'static str, &'static str),
    pub expiry: &'static str,
    pub clock: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures numbered_live_claim_rule(fields)))]
pub fn live_claim_fields() -> LiveClaimFields {
    LiveClaimFields {
        fences: (
            "$workspace_operation_claim.work_fence",
            "$record.work.lease.fence",
        ),
        holders: ("$op_lease.owner_member", "$record.work.lease.holder"),
        expiry: "$op_lease.lease_until_ms",
        clock: "$$NOW",
    }
}

/// The stored fields that bind a numbered Workspace operation to its claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaimField {
    Status,
    Operation,
    Claim,
    LeaseUntil,
    Deadline,
    ClaimedDeadline,
    WorkFence,
    OperationId,
    ClaimedOperationId,
    Kind,
    ClaimedKind,
    Fence,
    ClaimedFence,
    AdmittedFence,
    ClaimedAdmittedFence,
    OriginatingFence,
    Owner,
    ClaimedOwner,
    Phase,
    ClaimedPhase,
    RecordFence,
    RecordHolder,
}

/// One comparison of the claim, as MongoDB evaluates it on the stored row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaimTest {
    Object(ClaimField),
    Integer(ClaimField),
    Text(ClaimField),
    NotEmpty(ClaimField),
    Positive(ClaimField),
    Same(ClaimField, ClaimField),
    /// A positive integer that is not above the current fence.
    WithinFence(ClaimField),
    /// The first field, or the second one when the first is missing or null, equals the third.
    DefaultedSame(ClaimField, ClaimField, ClaimField),
    /// Both fields are missing, or both hold the same number within the current fence.
    BothOrNeither(ClaimField, ClaimField),
    StatusOfKind([(&'static str, &'static str); 2]),
    PhaseIn([&'static str; 2]),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimBinding {
    pub shape: [ClaimTest; 11],
    pub fences: [ClaimTest; 7],
    pub custody: [ClaimTest; 5],
}

#[cfg_attr(verus_keep_ghost, verus_spec(binding => ensures claim_binding_rule(binding)))]
pub fn claim_binding() -> ClaimBinding {
    use ClaimField::*;
    let labels = claim_labels();
    ClaimBinding {
        shape: [
            ClaimTest::Object(Operation),
            ClaimTest::Object(Claim),
            ClaimTest::Integer(LeaseUntil),
            ClaimTest::Integer(Deadline),
            ClaimTest::Integer(ClaimedDeadline),
            ClaimTest::Integer(WorkFence),
            ClaimTest::Text(OperationId),
            ClaimTest::NotEmpty(OperationId),
            ClaimTest::Same(OperationId, ClaimedOperationId),
            ClaimTest::Same(Kind, ClaimedKind),
            ClaimTest::StatusOfKind([labels.creating, labels.removing]),
        ],
        fences: [
            ClaimTest::Integer(Fence),
            ClaimTest::Integer(ClaimedFence),
            ClaimTest::Positive(Fence),
            ClaimTest::Same(Fence, ClaimedFence),
            ClaimTest::WithinFence(OriginatingFence),
            ClaimTest::DefaultedSame(AdmittedFence, Fence, OriginatingFence),
            ClaimTest::BothOrNeither(AdmittedFence, ClaimedAdmittedFence),
        ],
        custody: [
            ClaimTest::Same(Owner, ClaimedOwner),
            ClaimTest::Same(Phase, ClaimedPhase),
            ClaimTest::PhaseIn(labels.phases),
            ClaimTest::Same(Deadline, ClaimedDeadline),
            ClaimTest::Positive(WorkFence),
        ],
    }
}

/// What a bound operation needs besides to keep the live ordinary claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LiveClaim {
    pub same: [(ClaimField, ClaimField); 2],
    /// Compares the lease end, which the binding requires to be an integer.
    pub lease_operator: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures live_claim_rule(live)))]
pub fn live_claim() -> LiveClaim {
    let lease = server_time_test(StoredTime::Held);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall |until: int, now: int| #[trigger] server_time_passes(
            ServerTimeTest { refuse_unreadable: false, operator: lease.operator }, Some(until), now,
        ) == server_time_passes(lease, Some(until), now) by {}
    }
    LiveClaim {
        same: [
            (ClaimField::WorkFence, ClaimField::RecordFence),
            (ClaimField::Owner, ClaimField::RecordHolder),
        ],
        lease_operator: lease.operator,
    }
}

/// A condition of the renewal itself, evaluated at the write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RenewalGate {
    LeaseDoesNotShrink,
    RequestIsLater,
    /// Compared as the stored text, which has whole seconds.
    DeadlineIsALaterSecond,
}

/// How the new work deadline joins the stored expiry, the request and the term.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NumberedRenewal {
    pub gates: [RenewalGate; 3],
    pub kept: &'static str,
    pub capped: &'static str,
    pub copies: [&'static str; 2],
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures numbered_renewal_rule(plan)))]
pub fn numbered_renewal() -> NumberedRenewal {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("$min"); reveal_strlit("$max"); }
    NumberedRenewal {
        gates: [
            RenewalGate::LeaseDoesNotShrink,
            RenewalGate::RequestIsLater,
            RenewalGate::DeadlineIsALaterSecond,
        ],
        kept: "$max",
        capped: "$min",
        copies: ["work_lease_expires_at", "record.work.lease.expires_at"],
    }
}
