//! Original numbered Workspace custody coordinates used by the Mongo guards.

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
