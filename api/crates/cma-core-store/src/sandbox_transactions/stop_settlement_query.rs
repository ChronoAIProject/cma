//! BSON predicate for the guarded numbered Stop publication.

use cma_sandbox_domain::lease::ActiveOpLease;
use mongodb::bson::{doc, Document};

use super::stop_settlement::{stop_write_guard, StopWriteOverflow};

pub struct StopWriteIdentity<'a> {
    pub owner: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub worktree: &'a str,
}

// formal: core — Encode the exact Stop scope, operation and live-lease filter. | BSON Document | Stop policy comes from the checked guard. | sandbox_transactions::stop_settlement::stop_write_guard
pub fn settlement_predicate(
    identity: StopWriteIdentity<'_>,
    revision: u64,
    lease: &ActiveOpLease,
) -> Result<Document, StopWriteOverflow> {
    let lease = lease.observe();
    let guard = stop_write_guard(revision, lease.origin, lease.fence)?;
    Ok(doc! {
        "owner": identity.owner,
        "workspace_id": identity.workspace,
        "sandbox_id": identity.sandbox,
        "worktree_id": identity.worktree,
        "revision": guard.revision,
        "op_lease.op_id": lease.id,
        "op_lease.op_kind": guard.kind,
        "op_lease.phase": guard.phase,
        "op_lease.owner_member": lease.owner,
        "op_lease.admitted_fence": guard.admitted_fence,
        "op_lease.deadline_at_ms": lease.deadline_ms,
        "$expr": {"$and": [
            {"$eq": [{"$type": "$_id"}, "string"]},
            {"$eq": [{"$type": "$status"}, "string"]},
            {"$eq": [{"$type": "$owner"}, "string"]},
            {"$eq": [{"$type": "$workspace_id"}, "string"]},
            {"$eq": [{"$type": "$sandbox_id"}, "string"]},
            {"$eq": [{"$type": "$worktree_id"}, "string"]},
            {"$in": [{"$type": "$revision"}, ["int", "long"]]},
            {"$eq": [{"$type": "$op_lease"}, "object"]},
            {"$eq": [{"$type": "$op_lease.op_id"}, "string"]},
            {"$eq": [{"$type": "$op_lease.op_kind"}, "string"]},
            {"$eq": [{"$type": "$op_lease.phase"}, "string"]},
            {"$eq": [{"$type": "$op_lease.owner_member"}, "string"]},
            {"$in": [{"$type": "$op_lease.admitted_fence"}, ["missing", "null", "int", "long"]]},
            {"$in": [{"$type": guard.expiry}, ["int", "long"]]},
            {"$in": [{"$type": "$op_lease.deadline_at_ms"}, ["int", "long"]]},
            {(guard.live_comparison): [guard.expiry, {"$toLong": guard.clock}]},
        ]},
    })
}
