use cma_am_mongo_primitives::guarded::{lifecycle_admission_filter, GuardedWriteError};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::{
    apply_retained_reopen, RetainedReopenAccepted, RetainedReopenPath, RetainedReopenReceipt,
    RetainedReopenRequest, Sandbox, SandboxEvent, SandboxStatus, SandboxStoreError,
};
use layer2_core::{sandbox_shard_id, DeterministicKeyTree};
use mongodb::{
    bson::{self, doc, Bson, Document, Timestamp},
    options::ReadConcern,
    ClientSession,
};
use sha2::{Digest, Sha256};

use super::{domain, history, unavailable, ApplyError, MongoSandboxStore, FIELD};
use crate::store::{
    agent_log_integrity::IntegrityFailurePolicy,
    agent_log_segments::transaction_scope::TransactionScope,
    sandbox_events::{append_with_receipt, reconcile_event_with_snapshot_session},
    sandbox_mongo::{record_bson, signed, DOCUMENT_SCHEMA_VERSION},
    sandboxes::{read_sandbox, sandbox_replacement_fields},
};

const OPERATION_PREFIX: &str = "retained-reopen:";
const EVENT_SEQ_FIELD: &str = "idle_reopen_event_seq";

pub(super) enum Applied {
    Replay(RetainedReopenAccepted),
    Commit {
        receipt: Box<RetainedReopenReceipt>,
        event: SandboxEvent,
        repeat: bool,
    },
}

pub(super) fn read_receipt(
    row: &Document,
) -> Result<Option<RetainedReopenReceipt>, SandboxStoreError> {
    let parent = read_sandbox(row)?;
    let Some(value) = row.get(FIELD) else {
        return Ok(None);
    };
    let receipt: RetainedReopenReceipt = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|_| SandboxStoreError::Corrupt("retained reopening receipt is invalid".into()))?;
    validate_receipt(&receipt, &parent)?;
    Ok(Some(receipt))
}

pub(super) fn validate_receipt(
    receipt: &RetainedReopenReceipt,
    parent: &Sandbox,
) -> Result<(), SandboxStoreError> {
    if receipt.version != 1
        || receipt.sandbox_id != parent.id
        || receipt.owner != parent.owner
        || receipt.expected_revision.checked_add(1) != Some(receipt.accepted.revision)
        || receipt.accepted.revision > parent.revision
        || [
            &receipt.key_sha256,
            &receipt.snapshot_sha256,
            &receipt.result_sha256,
        ]
        .iter()
        .any(|hash| {
            hash.len() != 64
                || !hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        || layer2_core::seconds_from_rfc3339(&receipt.accepted.accepted_at).is_none()
        || !receipt_has_operation_authority(receipt, parent)
    {
        return Err(SandboxStoreError::Corrupt(
            "retained reopening receipt authority is invalid".into(),
        ));
    }
    Ok(())
}

fn receipt_has_operation_authority(receipt: &RetainedReopenReceipt, parent: &Sandbox) -> bool {
    let Some(suffix) = receipt.accepted.operation_id.strip_prefix(OPERATION_PREFIX) else {
        // Historical receipts predate numbered operation custody.
        return true;
    };
    let Some(fence) = suffix
        .rsplit_once(':')
        .and_then(|(_, fence)| fence.parse::<u64>().ok())
        .filter(|fence| *fence > 0)
    else {
        return false;
    };
    receipt.accepted.operation_id
        == operation_id(
            parent,
            receipt.expected_revision,
            &receipt.key_sha256,
            fence,
        )
        && parent.operation_lease().is_some_and(|lease| {
            if lease.op_id == receipt.accepted.operation_id {
                lease.op_kind == MajorOpKind::ReviveSandbox && lease.originating_fence() == fence
            } else {
                receipt.accepted.revision < parent.revision && lease.originating_fence() > fence
            }
        })
}

pub(super) async fn apply_scoped(
    store: &MongoSandboxStore,
    request: &RetainedReopenRequest,
    mut scope: TransactionScope<'_>,
) -> Result<Applied, ApplyError> {
    let id = &request.snapshot.retained.sandbox.id;
    let row = scope
        .find_one(&store.sandboxes, doc! {"_id":id.as_str()})
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let expected = &request.snapshot.retained.sandbox;
    let parent = read_sandbox(&row).map_err(ApplyError::Domain)?;
    if parent.owner != expected.owner {
        return Err(ApplyError::Domain(SandboxStoreError::NotFound));
    }
    let previous = scope
        .retained_reopen_history(store, &row, &request.key_sha256)
        .await?;
    if let Some(receipt) = previous.replay {
        if receipt.expected_revision != expected.revision {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        return Ok(Applied::Replay(receipt.accepted));
    }
    let repeat = previous.latest_revision.is_some();
    if previous.latest_revision.is_some_and(|latest| {
        !request.repeat_authorized
            || parent.status != SandboxStatus::Failed
            || parent.revision <= latest
    }) || parent.revision != expected.revision
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let (current, last_seq) = scope
        .retained_reopen_view(
            store,
            id,
            RetainedReopenPath::Idle,
            IntegrityFailurePolicy::Quarantine,
        )
        .await?;
    let previous = &current.retained.sandbox;
    let lease = propose_lease(store, previous, request).await?;
    let (next, receipt, event) =
        apply_retained_reopen(&current, request, lease.clone()).map_err(ApplyError::Domain)?;
    let session = scope.release();
    for agent in &current.retained.agents {
        crate::store::agent_capacity_recovery::source::fence_agent(
            store,
            agent,
            "sandbox_recovery_fence",
            session,
        )
        .await?;
    }
    fence_membership(store, &current, session).await?;
    let mut fields = admission_fields(&row, previous, &next, &lease)?;
    let lease_duration_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
        .expect("fixed lease duration fits in i64");
    let mut predicate = doc! {
        "owner": expected.owner.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION, "revision": number(expected.revision)?,
        "last_seq": number(last_seq)?,
        "op_lease": row.get("op_lease").cloned().unwrap_or(Bson::Null),
        "owner_epoch": row.get("owner_epoch").cloned().unwrap_or(Bson::Null),
        "runtime_generation": row.get("runtime_generation").cloned().unwrap_or(Bson::Null),
        "channel_reuse_cleanup_execution": { "$exists": false },
        "channel_retirement_finalization": { "$exists": false },
        "$expr": { "$and": [
            { "$lt": [{ "$toLong": "$$NOW" }, lease.lease_until_ms] },
            { "$lte": [lease.lease_until_ms, { "$add": [{ "$toLong": "$$NOW" }, lease_duration_ms] }] },
        ] },
    };
    let event_seq = last_seq
        .checked_add(1)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    // Find the admission receipt in the same snapshot even for a repeat.
    fields.insert(EVENT_SEQ_FIELD, number(event_seq)?);
    let event_receipt = if repeat {
        Some(history::Receipt::Idle(receipt.clone()).document(event_seq)?)
    } else {
        fields.insert(
            FIELD,
            record_bson(&receipt).map_err(|_| domain("recovery receipt cannot be encoded"))?,
        );
        predicate.insert(FIELD, doc! { "$exists": false });
        None
    };
    let filter = lifecycle_admission_filter(
        expected.id.as_str(),
        previous.operation_lease().map(|lease| lease.op_fence),
        SandboxStatus::Failed.as_str(),
        predicate,
    )
    .map_err(|error| match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(error) => ApplyError::Domain(SandboxStoreError::Corrupt(error)),
    })?;
    let mut mutation = crate::store::work_lease_update::replacement(fields);
    mutation.push(doc! { "$unset": [
        "op_retry_at_ms", "op_rollback_cause", "op_committed_phase",
        "op_revive_dispatch", "op_revive_receipt_sha256", "op_revive_rollback_sha256",
        "op_revive_rollback_suspend_permit", "op_runtime_transition_permit",
        "op_pause_receipt_sha256", "op_revive_credential_renewal",
    ] });
    let written = store
        .sandboxes
        .update_one(crate::store::work_schema::query(filter), mutation)
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    require_one(written.matched_count)?;
    crate::store::sandbox_usage::save::record_saved(store, session, &next, expected.revision)
        .await?;
    let event = append_with_receipt(
        store,
        session,
        &expected.id,
        request.requested_at.clone(),
        event,
        event_receipt,
    )
    .await?;
    Ok(Applied::Commit {
        receipt: Box::new(receipt),
        event,
        repeat,
    })
}

async fn propose_lease(
    store: &MongoSandboxStore,
    previous: &Sandbox,
    request: &RetainedReopenRequest,
) -> Result<ActiveOpLease, ApplyError> {
    let now = store
        .sandbox_phases("failed")
        .server_time_ms()
        .await
        .map_err(ApplyError::Domain)?;
    let shard = sandbox_shard_id(previous.id.as_str());
    let member = store
        .sandbox_admission_routing()
        .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
        .and_then(|view| {
            view.owner_of(shard)
                .map(|member| member.instance_id.clone())
        })
        .ok_or_else(|| {
            ApplyError::Domain(unavailable("retained reopening placement unavailable"))
        })?;
    let predecessor = previous.operation_lease();
    let fence = predecessor
        .map_or(0, |lease| lease.op_fence)
        .checked_add(1)
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    ActiveOpLease::successor(
        predecessor,
        operation_id(previous, previous.revision, &request.key_sha256, fence),
        MajorOpKind::ReviveSandbox,
        member,
        now,
    )
    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))
}

fn operation_id(sandbox: &Sandbox, revision: u64, key_sha256: &str, fence: u64) -> String {
    let key = format!("{}:{revision}:{key_sha256}", sandbox.id);
    let id =
        DeterministicKeyTree::ingress_scope_key(sandbox.owner.as_str(), "retained-reopen", &key);
    format!("{OPERATION_PREFIX}{id}:{fence}")
}

fn admission_fields(
    row: &Document,
    previous: &Sandbox,
    next: &Sandbox,
    lease: &ActiveOpLease,
) -> Result<Document, ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let shard = i32::from(sandbox_shard_id(next.id.as_str()));
    match row.get("shard_id") {
        None | Some(Bson::Null) => {}
        Some(Bson::Int32(value)) if *value == shard => {}
        Some(Bson::Int64(value)) if *value == i64::from(shard) => {}
        _ => return Err(conflict()),
    }
    let epoch = match row.get("owner_epoch") {
        Some(Bson::Int32(value)) if *value > 0 => i64::from(*value),
        Some(Bson::Int64(value)) if *value > 0 => *value,
        None | Some(Bson::Null) if previous.operation_lease().is_none() => 1,
        _ => return Err(conflict()),
    };
    let binding = next.runtime.as_ref().ok_or_else(conflict)?;
    let generation = binding
        .provision_generation
        .filter(|value| *value > 0)
        .ok_or_else(conflict)?;
    let generation = number(generation)?;
    match row.get("runtime_generation") {
        None | Some(Bson::Null) => {}
        Some(Bson::Int32(value)) if i64::from(*value) == generation => {}
        Some(Bson::Int64(value)) if *value == generation => {}
        _ => return Err(conflict()),
    }
    let claim = next
        .lifecycle
        .home
        .as_ref()
        .filter(|home| !home.released && home.receipt.is_some())
        .and_then(|home| home.native_pool.as_ref())
        .filter(|native| !native.cleaned && native.cleanup.is_none())
        .and_then(|native| native.claim.as_ref())
        .ok_or_else(conflict)?;
    let mut fields = sandbox_replacement_fields(next).map_err(ApplyError::Domain)?;
    fields.extend(doc! {
        "op_lease": bson::serialize_to_document(lease)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?,
        "shard_id": shard,
        "owner_epoch": epoch,
        "runtime_generation": generation,
        "runtime_image": &binding.runtime_version,
        "op_attempt": 0_i64,
        "op_quiescence_target": {
            "kind": "allocation",
            "allocation_id": next.id.as_str(),
            "claim": { "uid": &claim.uid, "resource_version": &claim.resource_version },
            "controller": Bson::Null,
        },
    });
    Ok(fields)
}

pub(super) async fn fence_membership(
    store: &MongoSandboxStore,
    current: &layer2_core::sandbox::RetainedReopenSnapshot,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let id = &current.retained.sandbox.id;
    for workspace in &current.retained.workspaces {
        let written = store.workspaces.update_one(crate::store::work_schema::query(doc! {
            "_id": workspace.id.as_str(), "sandbox_id": id.as_str(),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION, "revision": number(workspace.revision)?,
        }), doc! { "$inc": { "sandbox_recovery_fence": 1_i64 } })
            .session(&mut *session).await.map_err(ApplyError::Driver)?;
        require_one(written.matched_count)?;
    }
    for tree in &current.worktrees {
        let written = store.worktrees.update_one(doc! {
            "_id": tree.id.as_str(), "sandbox_id": id.as_str(),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION, "revision": number(tree.revision)?,
        }, doc! { "$inc": { "sandbox_recovery_fence": 1_i64 } })
            .session(&mut *session).await.map_err(ApplyError::Driver)?;
        require_one(written.matched_count)?;
    }
    for (id, lane) in &current.command_lanes {
        if lane.last_order == 0 {
            continue;
        }
        let written = store
            .agent_command_orders
            .update_one(
                doc! {
                    "_id": id.as_str(), "last_order": number(lane.last_order)?,
                },
                doc! { "$inc": { "sandbox_recovery_fence": 1_i64 } },
            )
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        require_one(written.matched_count)?;
    }
    Ok(())
}

pub(super) async fn reconcile(
    store: &MongoSandboxStore,
    receipt: &RetainedReopenReceipt,
    event: &SandboxEvent,
    time: Timestamp,
    repeat: bool,
) -> Result<(), SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(time)
        .await
        .map_err(unavailable)?;
    let row = store
        .sandboxes
        .find_one(doc! { "_id": receipt.sandbox_id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unavailable)?
        .ok_or_else(|| unavailable("recovery receipt is unresolved"))?;
    let parent = read_sandbox(&row)?;
    let bytes = serde_json::to_vec(&parent).map_err(unavailable)?;
    let receipt_matches = if repeat {
        history::matches_event_receipt(
            store,
            event,
            history::Receipt::Idle(receipt.clone()),
            &mut session,
        )
        .await?
    } else {
        read_receipt(&row)?.as_ref() == Some(receipt)
    };
    let event_seq = number(event.seq).map_err(ApplyError::domain)?;
    if !receipt_matches
        || row.get_i64(EVENT_SEQ_FIELD).ok() != Some(event_seq)
        || !receipt_has_operation_authority(receipt, &parent)
        || format!("{:x}", Sha256::digest(bytes)) != receipt.result_sha256
        || reconcile_event_with_snapshot_session(store, event, &mut session)
            .await?
            .is_none()
    {
        return Err(unavailable("recovery receipt or event is unresolved"));
    }
    Ok(())
}

fn number(value: u64) -> Result<i64, ApplyError> {
    signed(value, "retained reopening fence")
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))
}
fn require_one(count: u64) -> Result<(), ApplyError> {
    if count == 1 {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

#[cfg(test)]
#[test]
fn idle_reopen_receipt_keeps_the_original_fence_after_takeover() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
    use layer2_core::sandbox::{RetainedReopenProof, TypedFailure};

    let mut parent = active_sandbox("sbx_idle_reopen_fixture");
    parent.revision = 2;
    let key = "a".repeat(64);
    let lease = ActiveOpLease::successor(
        None,
        operation_id(&parent, 1, &key, 1),
        MajorOpKind::ReviveSandbox,
        "fixture-member".into(),
        1_000,
    )
    .unwrap();
    let takeover = lease.take_over("fixture-successor".into(), 7_000).unwrap();
    let mut receipt = RetainedReopenReceipt {
        version: 1,
        owner: parent.owner.clone(),
        sandbox_id: parent.id.clone(),
        expected_revision: 1,
        key_sha256: key,
        snapshot_sha256: "b".repeat(64),
        result_sha256: "c".repeat(64),
        original_failure: TypedFailure {
            class: "runtime_lost".into(),
            detail: "fixture".into(),
        },
        proof: RetainedReopenProof {
            expected_runtime: parent.runtime.clone().unwrap(),
            observed_boot: "d".repeat(32),
            home_identity: "e".repeat(64),
            provider_plan: serde_json::Value::Null,
            provider_plan_sha256: "f".repeat(64),
            histories: Vec::new(),
        },
        accepted: RetainedReopenAccepted {
            operation_id: lease.op_id,
            revision: 2,
            accepted_at: "2026-09-05T00:30:00Z".into(),
        },
    };
    assert!(validate_receipt(&receipt, &parent).is_err());
    parent.hydrate_operation_lease(Some(takeover.clone()));
    validate_receipt(&receipt, &parent).unwrap();
    receipt.accepted.operation_id =
        operation_id(&parent, 1, &receipt.key_sha256, takeover.op_fence);
    assert!(validate_receipt(&receipt, &parent).is_err());
}
