//! Store the start of a rollback with the aggregate that records its failure.

use cma_kit_mongo::integer::signed_value;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{self, doc, Bson, Document};

/// Readers take the operation from its own field and never from the aggregate.
/// A write that starts the rollback therefore also stores the phase and its
/// cause, and only on the operation that was read. Any other write stays as it is.
// formal: blocked — Borrow both operations, bind the write to the stored one and name its two new fields. | BSON and Layer 2 Sandbox aggregate | Decided by cma_sandbox_domain::lease::ActiveOpLease::begins_rollback. | lifecycle_rollback::the_phase_and_its_cause_are_stored_with_the_failure
pub fn store_rollback_start(
    current: &Sandbox,
    next: &Sandbox,
    cause: Bson,
    filter: Document,
    fields: &mut Document,
) -> Result<Document, SandboxStoreError> {
    let (Some(stored), Some(started)) = (current.operation_lease(), next.operation_lease()) else {
        return Ok(filter);
    };
    if !started.begins_rollback(stored) {
        return Ok(filter);
    }
    let encoded = |phase| {
        bson::serialize_to_bson(phase)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    };
    let fence = signed_value(stored.op_fence).ok_or(SandboxStoreError::Conflict)?;
    fields.insert("op_lease.phase", encoded(&started.phase)?);
    fields.insert("op_rollback_cause", cause);
    Ok(doc! {"$and": [filter, {
        "op_lease.op_id": &stored.op_id,
        "op_lease.op_fence": fence,
        "op_lease.phase": encoded(&stored.phase)?,
    }]})
}
