use super::{AgentAdmission, ApplyError, MongoSandboxStore, SandboxStoreError, TransactionScope};
use crate::store::{
    sandbox_controls::atomic_pause_revive::SameImageRevive,
    sandbox_events::{append_in_transaction, event_id, read_event},
    sandbox_mongo::{signed, unsigned},
    sandbox_usage::save::record_saved,
    sandboxes::sandbox_replacement_fields,
};
use cma_core_store::agent_admission_parents::advance_sandbox;
use layer2_core::sandbox::{
    Sandbox, SandboxEvent, SandboxEventKind, SandboxReviveCause, SandboxStatus, Workspace,
};
use mongodb::bson::{doc, Bson};

pub(super) async fn advance_parent_for_child(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    current: &Sandbox,
    workspace: &Workspace,
    cause: SandboxReviveCause,
    scope: &mut TransactionScope<'_>,
) -> Result<(Sandbox, Option<SandboxEvent>), ApplyError> {
    if current.status != SandboxStatus::Paused {
        let mut next = current.clone();
        let event = admission
            .record_parent_admission(&mut next, workspace, cause, None)
            .map_err(ApplyError::Domain)?;
        advance_sandbox(
            store.core(),
            current,
            &next,
            sandbox_replacement_fields,
            scope.session(),
        )
        .await?;
        record_saved(store, scope.session(), &next, current.revision).await?;
        let event = match event {
            Some(kind) => Some(
                append_in_transaction(
                    store,
                    scope.session(),
                    &current.id,
                    admission.event_at.clone(),
                    kind,
                )
                .await?,
            ),
            None => None,
        };
        return Ok((next, event));
    }
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let bucket = layer2_core::sandbox_shard_id(current.id.as_str());
    let member = store
        .sandbox_admission_routing()
        .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
        .and_then(|view| view.owner_of(bucket).map(|owner| owner.instance_id.clone()))
        .ok_or_else(|| {
            ApplyError::Domain(SandboxStoreError::Unavailable(
                "Sandbox placement unavailable".into(),
            ))
        })?;
    let row = store.sandboxes
        .find_one(doc! {"_id": current.id.as_str(), "revision": i64::try_from(current.revision).map_err(|_| conflict())?})
        .projection(doc! {"owner_epoch": 1, "last_seq": 1})
        .session(scope.session())
        .await.map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    let owner_epoch = match row.get("owner_epoch") {
        Some(Bson::Int32(epoch)) if *epoch > 0 => *epoch as u64,
        Some(Bson::Int64(epoch)) if *epoch > 0 => *epoch as u64,
        None | Some(Bson::Null) => 0,
        _ => return Err(conflict()),
    };
    let key = format!("{}:{}", current.id, admission.creation_key);
    let operation_id = layer2_core::DeterministicKeyTree::ingress_scope_key(
        admission.owner.as_str(),
        "agent-child-revive",
        &key,
    );
    let (mut next, lease) = store
        .admit_same_image_revive(
            scope.session(),
            current,
            SameImageRevive {
                operation_id: &operation_id,
                owner_member: &member,
                owner_epoch,
                cause,
                at: &admission.event_at,
                pending_followup_update: None,
            },
        )
        .await
        .map_err(|error| match error {
            crate::store::sandbox_transactions::ApplyError::Domain(error) => {
                ApplyError::Domain(error)
            }
            crate::store::sandbox_transactions::ApplyError::Driver(error) => {
                ApplyError::Driver(error)
            }
        })?;
    let sequence_error = || ApplyError::Domain(SandboxStoreError::SequenceConflict);
    let sequence = row
        .get_i64("last_seq")
        .ok()
        .and_then(|seq| seq.checked_add(1))
        .ok_or_else(sequence_error)?;
    let update = store
        .sandboxes
        .update_one(
            doc! {
                "_id": next.id.as_str(), "status": "reviving", "last_seq": sequence,
                "revision": signed(next.revision, "Sandbox revision").map_err(|_| conflict())?,
                "op_lease.op_id": &lease.op_id,
                "op_lease.op_fence": signed(lease.op_fence, "Revive fence").map_err(|_| conflict())?,
            },
            doc! {"$set": {"record.last_activity_at": &admission.event_at}},
        )
        .session(scope.session())
        .await
        .map_err(ApplyError::Driver)?;
    if update.matched_count != 1 {
        return Err(conflict());
    }
    next.last_activity_at.clone_from(&admission.event_at);

    // Revive already appended this event in our transaction. Its exact sequence
    // remains part of the fresh creation receipt for unknown-commit readback.
    let sequence = unsigned(sequence, "Sandbox event sequence").map_err(|_| sequence_error())?;
    let event = store
        .sandbox_events
        .find_one(doc! {"_id": event_id(&next.id, sequence)})
        .session(scope.session())
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(sequence_error)?;
    let event = read_event(&event).map_err(ApplyError::Domain)?;
    if event.kind
        != (SandboxEventKind::StatusChanged {
            from: current.status,
            to: next.status,
        })
        || event.appended_at != admission.event_at
    {
        return Err(sequence_error());
    }
    Ok((next, Some(event)))
}
