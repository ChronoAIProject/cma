use super::*;
use crate::store::sandbox_transactions::sandbox_save::operation_phase::{
    guarded_error, unavailable, value,
};
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::operator_retirement_operation_id;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{Bson, DateTime};
use mongodb::ClientSession;

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

async fn stage(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    expected: &Sandbox,
    requested_at: &str,
    member: &str,
) -> Result<(Sandbox, SandboxEvent), ApplyError> {
    let identity = doc! {
        "_id": expected.id.as_str(),
        "owner": expected.owner.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
    };
    let row = store
        .sandboxes
        .find_one(crate::store::work_schema::query(identity.clone()))
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
    if current != *expected {
        return Err(conflict());
    }

    let now_ms = store
        .sandbox_phases(current.status.as_str())
        .server_time_ms()
        .await
        .map_err(ApplyError::Domain)?;
    let lease = ActiveOpLease::successor(
        current.operation_lease(),
        operator_retirement_operation_id(&current),
        MajorOpKind::RetireSandbox,
        member.to_owned(),
        now_ms,
    )
    .ok_or_else(conflict)?;
    let mut next = current.clone();
    next.begin_retirement(requested_at.to_owned(), lease.clone())
        .map_err(|_| conflict())?;
    crate::store::native_retirement_action::preserve_custody(&row, &current, &next)
        .map_err(ApplyError::Domain)?;

    let mut predicate = identity;
    predicate.insert(
        "revision",
        signed(current.revision, "Sandbox revision")
            .map_err(|message| ApplyError::Domain(SandboxStoreError::Corrupt(message)))?,
    );
    predicate.insert(
        "op_lease",
        row.get("op_lease").cloned().unwrap_or(Bson::Null),
    );
    predicate.insert("channel_reuse_cleanup_execution", doc! { "$exists": false });
    predicate.insert(
        "$expr",
        doc! { "$lt": [{ "$toLong": "$$NOW" }, lease.lease_until_ms] },
    );
    let predicate = crate::store::work_publication::sandbox(predicate, current.id.as_str())
        .map_err(ApplyError::Domain)?;
    let filter = lifecycle_admission_filter(
        current.id.as_str(),
        current.operation_lease().map(|previous| previous.op_fence),
        current.status.as_str(),
        predicate,
    )
    .map_err(guarded_error)
    .map_err(ApplyError::Domain)?;
    let mut fields = sandbox_replacement_fields(&next).map_err(ApplyError::Domain)?;
    fields.insert("op_lease", value(&lease).map_err(ApplyError::Domain)?);
    fields.insert(
        "shard_id",
        i32::from(layer2_core::sandbox_shard_id(next.id.as_str())),
    );
    fields.insert("op_attempt", 0_i64);
    let fence = signed(lease.op_fence, "retirement fence")
        .map_err(|message| ApplyError::Domain(SandboxStoreError::Corrupt(message)))?;
    fields.insert(
        "operator_retirement_admission",
        doc! {
            "op_id": &lease.op_id,
            "op_fence": fence,
        },
    );
    let mut update = crate::store::work_lease_update::replacement(fields);
    update.push(doc! { "$unset": [
        "pending_followup_update", "op_retry_at_ms", "op_rollback_cause",
        "op_committed_phase", "op_terminal_result",
    ] });
    let result = store
        .sandboxes
        .update_one(crate::store::work_schema::query(filter), update)
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if result.matched_count != 1 {
        return Err(conflict());
    }
    let event = append_in_transaction(
        store,
        session,
        &next.id,
        requested_at.to_owned(),
        SandboxEventKind::StatusChanged {
            from: current.status,
            to: next.status,
        },
    )
    .await?;
    Ok((next, event))
}

pub(super) async fn admit(
    store: &MongoSandboxStore,
    expected: &Sandbox,
    requested_at: &str,
) -> Result<Sandbox, SandboxStoreError> {
    DateTime::parse_rfc3339_str(requested_at)
        .map_err(|_| SandboxStoreError::InvalidTransaction("invalid retirement timestamp"))?;
    let member = store
        .agent_manager_instance()
        .ok_or(SandboxStoreError::InvalidTransaction(
            "operator retirement has no manager identity",
        ))?;
    let write_store = store.clone();
    let verify_store = store.clone();
    let expected = expected.clone();
    let requested_at = requested_at.to_owned();
    let member = member.to_owned();
    let (sandbox, _) = store
        .retirement_transaction(
            async move |session| {
                stage(&write_store, session, &expected, &requested_at, &member).await
            },
            async move |(sandbox, event)| {
                let mut session = verify_store
                    .client
                    .start_session()
                    .snapshot(true)
                    .await
                    .map_err(unavailable)?;
                let row = verify_store
                    .sandboxes
                    .find_one(doc! {
                        "_id": sandbox.id.as_str(),
                        "owner": sandbox.owner.as_str(),
                    })
                    .session(&mut session)
                    .await
                    .map_err(unavailable)?;
                let Some(row) = row else { return Ok(None) };
                if read_sandbox(&row)? != sandbox
                    || reconcile_event_with_snapshot_session(&verify_store, &event, &mut session)
                        .await?
                        .is_none()
                {
                    return Ok(None);
                }
                Ok(Some((sandbox, event)))
            },
        )
        .await?;
    store.sandbox_admitted.notify_one();
    Ok(sandbox)
}
