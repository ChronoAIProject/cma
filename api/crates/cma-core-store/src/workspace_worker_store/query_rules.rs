//! Query and update values encoded by the Workspace worker's MongoDB adapter.

use super::LeaseFences;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("query_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LeaseExpiry<'a> {
    Unleased(&'static str),
    Expired(&'static str, &'static str, &'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DueLease<'a> {
    pub schema: i64,
    pub shards: Vec<i32>,
    pub pending: bool,
    pub ready_through: &'a str,
    pub lease_options: [LeaseExpiry<'a>; 2],
    pub cutoff_comparison: &'static str,
    pub shard_membership: &'static str,
    pub conjunction: &'static str,
    pub alternative: &'static str,
    pub existence: &'static str,
    pub preparation: (&'static str, &'static str),
    pub removal: (&'static str, &'static str),
    pub orphan_status: &'static str,
    pub orphan_operation_exists: bool,
    pub orphan_next_fence: i64,
    pub orphan_attempts: i64,
    pub orphan_null_fields: (&'static str, &'static str, &'static str),
}

// Rule — Discover due work in the requested shards, including only first-preparation orphans.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures due_workspace_lease_rule(schema, shards@, now, result)))]
pub fn due_lease(schema: i64, shards: Vec<i32>, now: &str) -> DueLease<'_> {
    DueLease {
        schema,
        shards,
        pending: true,
        ready_through: now,
        lease_options: [
            LeaseExpiry::Unleased("work_lease_expires_at"),
            LeaseExpiry::Expired("work_lease_expires_at", "$lte", now),
        ],
        cutoff_comparison: "$lte",
        shard_membership: "$in",
        conjunction: "$and",
        alternative: "$or",
        existence: "$exists",
        preparation: ("preparing", "create_workspace"),
        removal: ("removing", "remove_workspace"),
        orphan_status: "preparing",
        orphan_operation_exists: false,
        orphan_next_fence: 1,
        orphan_attempts: 0,
        orphan_null_fields: (
            "record.work.lease",
            "record.work.prepare_recovery",
            "record.resolved_commit",
        ),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DueLeaseOrder {
    pub first: (&'static str, i32),
    pub second: (&'static str, i32),
    pub limit: i64,
}

// Rule — Order due Workspaces by ascending readiness then ascending identity, using the requested limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures due_workspace_order_rule(limit, result)))]
pub fn due_order(limit: u16) -> DueLeaseOrder {
    DueLeaseOrder {
        first: ("work_ready_at", 1),
        second: ("_id", 1),
        limit: i64::from(limit),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OrphanLease<'a> {
    pub id: &'a str,
    pub revision: i64,
    pub projection: (&'static str, i32),
}

// Rule — Look up only the requested Workspace revision and project its numbered operation lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures orphan_workspace_lease_rule(id, revision, result)))]
pub fn orphan_lease(id: &str, revision: i64) -> OrphanLease<'_> {
    OrphanLease {
        id,
        revision,
        projection: ("op_lease", 1),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NumberedLease<I, D> {
    pub id: I,
    pub lease: &'static str,
    pub claim: &'static str,
    pub target: &'static str,
    pub clock: &'static str,
    pub clock_conversion: &'static str,
    pub binding: D,
    pub conjunction: &'static str,
    pub comparison: &'static str,
    pub claim_fence: &'static str,
    pub previous: i64,
}

// Rule — Read the supplied Workspace and require both the caller's binding and the prior work fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures numbered_workspace_lease_rule(id, binding, fences, result)))]
pub fn numbered_lease<I, D>(id: I, binding: D, fences: LeaseFences) -> NumberedLease<I, D> {
    NumberedLease {
        id,
        lease: "op_lease",
        claim: "workspace_operation_claim",
        target: "workspace_effect_target",
        clock: "$$NOW",
        clock_conversion: "$toLong",
        binding,
        conjunction: "$and",
        comparison: "$eq",
        claim_fence: "$workspace_operation_claim.work_fence",
        previous: fences.previous,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NumberedLeaseWrite<'a, D> {
    pub operation: D,
    pub omit_from_claim: &'static str,
    pub work_fence: i64,
    pub originating_fence: i64,
    pub work_expiry: &'a str,
    pub record_expiry: &'a str,
}

// Rule — Retain the original operation and mirror the same ordinary expiry beside both claim fences.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures numbered_workspace_write_rule(operation, work_fence, originating_fence, expires_at, result)))]
pub fn numbered_write<D>(
    operation: D,
    work_fence: i64,
    originating_fence: i64,
    expires_at: &str,
) -> NumberedLeaseWrite<'_, D> {
    NumberedLeaseWrite {
        operation,
        omit_from_claim: "lease_until_ms",
        work_fence,
        originating_fence,
        work_expiry: expires_at,
        record_expiry: expires_at,
    }
}
