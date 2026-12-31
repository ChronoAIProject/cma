//! Restart the failed launch of a Trigger under a new Provisioning lease.

use super::launch_repair_readback::rules::{launch_key_source, LaunchKeySource};
use super::launch_repair_readback::{launch_repair_epoch, launch_repair_target};
use super::operation_phase::guarded_error;
use super::sandbox_save_rules::{repair_admitted, repair_follows, repaired_launch, RepairClaim};
use crate::guarded::lifecycle_admission_filter;
use cma_kit_mongo::signed;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEventKind, SandboxOrigin};
use layer2_core::{sandbox_shard_id, DeterministicKeyTree};
use mongodb::bson::{self, doc, Bson, Document};

// formal: no decision — Construct the existing conflict.
fn conflict() -> SandboxStoreError {
    SandboxStoreError::Conflict
}

/// The operation that one failed row and its launch derive.
// formal: blocked — Join the launch with the last operation of the row and hash it for the owner. | Derived key library | Decided by sandbox_transactions::launch_repair_readback::rules::launch_key_source. | sandbox_save::a_repair_derives_its_operation_from_the_failed_row
pub fn repair_operation_id(sandbox: &Sandbox, launch_id: &str) -> String {
    let client_key = match launch_key_source(sandbox.operation_lease()) {
        LaunchKeySource::Predecessor(lease) => format!(
            "{}:{launch_id}:{}:{}",
            launch_id.len(),
            lease.op_fence,
            lease.op_id,
        ),
        LaunchKeySource::Original => format!("{}:{launch_id}", launch_id.len()),
    };
    DeterministicKeyTree::ingress_scope_key(
        sandbox.owner.as_str(),
        "sandbox-launch-service-grant-repair",
        &client_key,
    )
}

/// The lease that a repair proposes. It has no authority until the guarded
/// write and its event commit.
// formal: blocked — Let the aggregate issue the next lease of the row for the derived operation. | Layer 2 operation lease | No choice here. The lease refuses an exhausted fence. | sandbox_save::a_repair_takes_the_next_lease
pub fn repair_lease(
    sandbox: &Sandbox,
    launch_id: &str,
    member: String,
    now_ms: i64,
) -> Result<ActiveOpLease, SandboxStoreError> {
    ActiveOpLease::successor(
        sandbox.operation_lease(),
        repair_operation_id(sandbox, launch_id),
        MajorOpKind::ProvisionSandbox,
        member,
        now_ms,
    )
    .ok_or_else(conflict)
}

/// Add the fields of a repair and return its stricter filter. Every other save
/// keeps its own filter.
// formal: blocked — Name the launch of the failed row, check the claim, then build the fields and the filter. | Layer 2 Sandbox aggregate and BSON | Decided by sandbox_transactions::sandbox_save_rules::repaired_launch. | sandbox_save::only_a_failed_launch_is_repaired
pub fn repair_filter(
    row: &Document,
    current: &Sandbox,
    next: &Sandbox,
    event: (&str, &SandboxEventKind),
    member: impl FnOnce() -> Result<String, SandboxStoreError>,
    fields: &mut Document,
    saved_row: &Document,
) -> Result<Option<Document>, SandboxStoreError> {
    let trigger = match &current.origin {
        SandboxOrigin::Trigger { launch_id } => Some(launch_id.as_str()),
        SandboxOrigin::Manual | SandboxOrigin::Lifecycle { .. } => None,
    };
    let Some(launch_id) = repaired_launch(current.status, next.status, trigger) else {
        return Ok(None);
    };
    let lease = next.operation_lease().ok_or_else(conflict)?;
    if !claim_is_admitted(current, lease, launch_id, event.1, member)? {
        return Err(conflict());
    }
    if !repairs_exactly(current, next, launch_id, event.0, lease) {
        return Err(conflict());
    }
    fields.extend(repair_fields(row, current, next, lease)?);
    repaired_row_filter(row, current, next, lease, saved_row).map(Some)
}

// formal: blocked — Borrow the status change, the lease and the derived operation. | Layer 2 Sandbox event and operation lease | Decided by sandbox_transactions::sandbox_save_rules::repair_admitted. | sandbox_save::a_repair_belongs_to_its_member_and_operation
pub fn claim_is_admitted(
    current: &Sandbox,
    lease: &ActiveOpLease,
    launch_id: &str,
    event: &SandboxEventKind,
    member: impl FnOnce() -> Result<String, SandboxStoreError>,
) -> Result<bool, SandboxStoreError> {
    repair_admitted(
        RepairClaim {
            change: match event {
                SandboxEventKind::StatusChanged { from, to } => Some((*from, *to)),
                _ => None,
            },
            owner_member: &lease.owner_member,
            operation_id: &lease.op_id,
            derived_operation_id: &repair_operation_id(current, launch_id),
        },
        member,
    )
}

/// Reapply the aggregate transition to the transaction's predecessor.
// formal: blocked — Let the aggregate repair a copy of the stored Sandbox and compare it with the saved one. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::sandbox_save_rules::repair_follows. | sandbox_save::a_repair_changes_nothing_else
pub fn repairs_exactly(
    current: &Sandbox,
    next: &Sandbox,
    launch_id: &str,
    at: &str,
    lease: &ActiveOpLease,
) -> bool {
    let mut expected = current.clone();
    let repaired = expected.repair_service_grant_failure(launch_id, at.to_owned(), lease.clone());
    repair_follows(
        repaired.is_ok().then_some(&expected),
        next,
        |repaired, next| repaired == next,
    )
}

/// The operation fields of the repaired row.
// formal: blocked — Encode the lease, the receiver epoch, the generation and the provider target. | BSON and Serde | No choice here. | sandbox_save::a_repair_writes_its_operation
pub fn repair_fields(
    row: &Document,
    current: &Sandbox,
    next: &Sandbox,
    lease: &ActiveOpLease,
) -> Result<Document, SandboxStoreError> {
    let epoch = launch_repair_epoch(row.get("owner_epoch"), current.operation_lease().is_some())?;
    let generation = signed(
        current.lifecycle.runtime_generation_high_water,
        "runtime_generation",
    )
    .map_err(SandboxStoreError::Corrupt)?;
    let target = launch_repair_target(row, current)?;
    let serialize = |error: bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
    Ok(doc! {
        "op_lease": bson::serialize_to_document(lease).map_err(serialize)?,
        "shard_id": i32::from(sandbox_shard_id(next.id.as_str())),
        "owner_epoch": epoch,
        "runtime_generation": generation,
        "op_quiescence_target": bson::serialize_to_document(&target).map_err(serialize)?,
        "op_attempt": 0_i64,
    })
}

/// The failed row with its last lease and epoch, while the proposed lease is new.
// formal: blocked — Add the last lease, the epoch and the window of the new lease to the filter. | BSON | No choice here. The filter holds the comparison. | sandbox_save::a_repair_names_its_failed_row
pub fn repaired_row_filter(
    row: &Document,
    current: &Sandbox,
    next: &Sandbox,
    lease: &ActiveOpLease,
    saved_row: &Document,
) -> Result<Document, SandboxStoreError> {
    let predecessor = current.operation_lease().map(|lease| lease.op_fence);
    let admission_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
        .expect("the fixed lease duration fits in i64");
    lifecycle_admission_filter(
        next.id.as_str(),
        predecessor,
        "failed",
        doc! { "$and": [
            saved_row.clone(),
            doc! {
                "op_lease": row.get("op_lease").cloned().unwrap_or(Bson::Null),
                "owner_epoch": row.get("owner_epoch").cloned().unwrap_or(Bson::Null),
                "$expr": { "$and": [
                    { "$lt": [{ "$toLong": "$$NOW" }, lease.lease_until_ms] },
                    { "$lte": [lease.lease_until_ms, { "$add": [{ "$toLong": "$$NOW" }, admission_ms] }] },
                ] },
            },
        ] },
    )
    .map_err(guarded_error)
}
