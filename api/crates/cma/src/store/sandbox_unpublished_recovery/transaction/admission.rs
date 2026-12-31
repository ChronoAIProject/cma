//! Persist recovery proof and the new numbered operation under the same parent CAS.
use super::*;
use crate::store::sandbox_transactions::atomic_update::ImageUpdateTarget;
use crate::store::sandboxes::sandbox_replacement_fields;
use cma_core_store::agent_access_requests::worker_rules::exactly_one_match;
use cma_core_store::sandbox_storage::executing_home_recovery::rules::next_recovery_admission_generation;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::{
    apply_unpublished_runtime_recovery, SandboxUnpublishedRecoveryMutation,
};
use layer2_core::{sandbox_shard_id, DeterministicKeyTree};
use mongodb::bson::{self, Bson};

pub(super) async fn commit(
    store: &MongoSandboxStore,
    current: &SandboxUnpublishedRecoverySnapshot,
    request: &SandboxUnpublishedRecoveryRequest,
    last_seq: u64,
    session: &mut ClientSession,
) -> Result<SandboxUnpublishedRecoveryMutation, ApplyError> {
    let parent = &current.sandbox;
    let shard = sandbox_shard_id(parent.id.as_str());
    let member = store
        .sandbox_admission_routing()
        .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
        .and_then(|view| {
            view.owner_of(shard)
                .map(|member| member.instance_id.clone())
        })
        .ok_or_else(|| {
            ApplyError::Domain(SandboxStoreError::Unavailable(
                "Sandbox recovery placement is unavailable".into(),
            ))
        })?;
    let now_ms = store
        .sandbox_phases(parent.status.as_str())
        .server_time_ms()
        .await
        .map_err(ApplyError::Domain)?;
    let op_id =
        DeterministicKeyTree::new(parent.id.as_str(), "unpublished-recovery", parent.revision)
            .supervisor_operation_key("update.admit_unpublished_recovery")
            .to_string();
    let lease = ActiveOpLease::successor(
        parent.operation_lease(),
        op_id,
        MajorOpKind::UpdateSandboxImage,
        member,
        now_ms,
    )
    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let mutation = apply_unpublished_runtime_recovery(current, request, lease.clone())
        .map_err(ApplyError::Domain)?;
    let mut fields = sandbox_replacement_fields(&mutation.sandbox).map_err(ApplyError::Domain)?;
    let original = mutation
        .sandbox
        .lifecycle
        .suspended_runtime
        .as_deref()
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let claim = mutation
        .sandbox
        .lifecycle
        .home
        .as_deref()
        .and_then(|home| home.retained_native_claim())
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let generation = next_recovery_admission_generation(
        mutation.sandbox.lifecycle.runtime_generation_high_water,
    )
    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let target = ImageUpdateTarget {
        request_id: lease.op_id.clone(),
        operation_id: lease.op_id.clone(),
        origin_fence: lease.originating_fence(),
        target_image: request.target_runtime_version.clone(),
        original: original.clone(),
        generation,
    };
    fields.extend(doc! {
        "op_lease": bson::serialize_to_document(&lease).map_err(|err| corrupt(err.to_string()))?,
        "rollback_image": &original.runtime_version,
        "runtime_image": &original.runtime_version,
        "runtime_generation": signed(generation, "recovery runtime generation").map_err(corrupt)?,
        "op_attempt": 0_i64,
        "shard_id": i32::from(shard),
        "op_image_update_target": bson::serialize_to_document(&target).map_err(|err| corrupt(err.to_string()))?,
        "op_quiescence_target": {
            "kind": "allocation",
            "allocation_id": parent.id.as_str(),
            "claim": { "uid": &claim.uid, "resource_version": &claim.resource_version },
            "controller": Bson::Null,
        },
    });
    let mut update = crate::store::work_lease_update::replacement(fields);
    update.push(
        doc! { "$unset": ["op_retry_at_ms", "op_rollback_cause", "op_committed_phase",
        "op_terminal_result", "op_image_update_rollback", "op_image_update_target_dispatch",
        "op_image_update_anchor_dispatch", "op_image_update_suspend_original",
        "op_image_update_suspend_rollback_source", "op_image_update_start_target",
        "op_image_update_suspend_target", "op_image_update_start_anchor",
        "op_image_update_suspend_anchor"] },
    );
    let predecessor = parent
        .operation_lease()
        .map(bson::serialize_to_bson)
        .transpose()
        .map_err(|err| corrupt(err.to_string()))?
        .unwrap_or(Bson::Null);
    let result = store
        .sandboxes
        .update_one(
            crate::store::work_schema::query(doc! {
                "_id": parent.id.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "status": parent.status.as_str(),
                "op_lease": predecessor,
                "channel_reuse_cleanup_execution": { "$exists": false },
                "channel_retirement_finalization": { "$exists": false },
                "revision": signed(parent.revision, "recovery Sandbox revision").map_err(corrupt)?,
                "last_seq": signed(last_seq, "recovery Sandbox event sequence").map_err(corrupt)?,
                "$expr": { "$lt": [{ "$toLong": "$$NOW" }, lease.lease_until_ms] },
            }),
            update,
        )
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if !exactly_one_match(result.matched_count) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok(mutation)
}
