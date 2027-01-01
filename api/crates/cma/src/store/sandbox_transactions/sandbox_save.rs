//! Commit one fenced Sandbox state transition with its ledger event.
use super::*;
use crate::store::agent_commands::binding::CommandReviveOperation;
use layer2_core::sandbox::{agent_io::CommandRevivalAuthorization, Sandbox, SandboxStatus};

pub(super) async fn apply(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    revival: (
        Option<&CommandRevivalAuthorization>,
        Option<&layer3_adapter::ReleasedRuntime>,
    ),
    expected_revision: u64,
    sandbox: &Sandbox,
    event_at: &str,
    event: &SandboxEventKind,
    credit: Option<&CreditPreflight>,
) -> Result<Receipt, ApplyError> {
    let next = expected_revision
        .checked_add(1)
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    if sandbox.revision != next {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let aggregate = store
        .sandboxes
        .find_one(crate::store::work_schema::query(doc! {
            "_id": sandbox.id.as_str(),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        }))
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    let Some(aggregate) = aggregate else {
        let exists = store
            .sandboxes
            .find_one(doc! { "_id": sandbox.id.as_str() })
            .projection(doc! { "_id": 1 })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .is_some();
        return Err(ApplyError::Domain(if exists {
            SandboxStoreError::Conflict
        } else {
            SandboxStoreError::NotFound
        }));
    };
    let current = read_sandbox(&aggregate).map_err(ApplyError::Domain)?;
    if current.revision != expected_revision
        || current.lifecycle.runtime_image_origin != sandbox.lifecycle.runtime_image_origin
        || current.lifecycle.trigger_machine_image != sandbox.lifecycle.trigger_machine_image
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    crate::store::native_retirement_action::preserve_custody(&aggregate, &current, sandbox)
        .map_err(ApplyError::Domain)?;
    current
        .validate_retirement_archive_successor(sandbox)
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    store
        .core()
        .require_legacy_reuse_quiescence(&current, sandbox, session)
        .await?;
    if revival.0.is_none() && current.runtime_update_request() != sandbox.runtime_update_request() {
        if let (Some(release), Some(lane)) = (revival.1, current.managed_runtime_lane()) {
            store
                .fence_released_admission(release, lane, session)
                .await
                .map_err(ApplyError::Domain)?;
        }
    }
    let revival_receipt =
        command_revival::fence(store, session, revival.0, sandbox, event_at, event, credit).await?;
    current
        .validate_service_access_transaction(sandbox, event, event_at)
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    current
        .validate_unpublished_recovery_save(sandbox)
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    current
        .validate_checkpoint_capture_successor(sandbox)
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    layer2_core::sandbox::ProvisioningExecution::validate_successor(
        current.work.execution,
        sandbox.work.execution,
    )
    .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    current
        .validate_runtime_generation_successor(sandbox)
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    let previous = aggregate
        .get_i64("last_seq")
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))
        .and_then(|value| {
            unsigned(value, "sandbox event sequence")
                .map_err(SandboxStoreError::Corrupt)
                .map_err(ApplyError::Domain)
        })?;
    let seq = previous
        .checked_add(1)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    let saved_event = SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq,
        appended_at: event_at.to_owned(),
        kind: event.clone(),
    };
    if let Some(proof) = revival.0.filter(|_| {
        current.status == SandboxStatus::Paused && sandbox.status == SandboxStatus::Reviving
    }) {
        store
            .stage_command_revive(session, &current, &aggregate, sandbox)
            .await?;
        let lease = sandbox
            .in_flight_operation()
            .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
        store
            .park_revive_trigger(
                session,
                CommandReviveOperation {
                    sandbox_id: &sandbox.id,
                    op_id: &lease.op_id,
                    op_fence: lease.op_fence,
                },
                proof.command().clone(),
            )
            .await
            .map_err(command_revival::command_error)?;
        return Ok(Receipt::SaveSandbox(saved_event, revival_receipt, None));
    }
    let mut fields = sandbox_replacement_fields(sandbox).map_err(ApplyError::Domain)?;
    let (origin_type, origin_launch_id, origin_operation_id) =
        sandbox_origin_fields(sandbox).map_err(ApplyError::Domain)?;
    fields.insert(
        "last_seq",
        signed(seq, "sandbox event sequence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
    );
    let predicate = crate::store::work_publication::sandbox(
        doc! {
            "_id": sandbox.id.as_str(),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "channel_reuse_cleanup_execution": { "$exists": false },
            "revision": signed(expected_revision, "expected sandbox revision")
                .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
            "last_seq": signed(previous, "sandbox event sequence")
                .map_err(SandboxStoreError::Corrupt)
                .map_err(ApplyError::Domain)?,
            "origin_type": origin_type, "origin_launch_id": origin_launch_id,
            "origin_operation_id": origin_operation_id,
        },
        sandbox.id.as_str(),
    )
    .map_err(ApplyError::Domain)?;
    let repair = super::commit::launch_grant_repair::guard(
        store,
        &aggregate,
        &current,
        sandbox,
        (event_at, event),
        &mut fields,
        predicate.clone(),
    )
    .map_err(ApplyError::Domain)?;
    use super::LaunchRepairReceipt;
    use cma_core_store::sandbox_transactions::launch_repair_receipt::CLEARED_FIELDS;
    let repair_receipt = if repair.is_some() {
        cma_core_store::sandbox_transactions::launch_repair_readback::qualify_launch_workspace(
            store,
            &store.workspaces,
            session,
            &aggregate,
            &current,
            sandbox,
            &mut fields,
            |store, session, reference| {
                Box::pin(crate::store::sandboxes::read_admitted_workspace_profile(
                    store, session, reference,
                ))
            },
            crate::store::sandboxes::valid_admitted_workspace_profile,
        )
        .await?;
        store
            .check_fresh_runtime_credit(session, &current, credit)
            .await
            .map_err(ApplyError::Driver)?
            .map_err(ApplyError::Domain)?;
        Some(LaunchRepairReceipt::capture(&fields).map_err(ApplyError::Domain)?)
    } else {
        None
    };
    let mut update = crate::store::work_lease_update::replacement(fields);
    if repair_receipt.is_some() {
        update.push(doc! { "$unset": CLEARED_FIELDS.to_vec() });
    }
    let advanced = store
        .sandboxes
        .update_one(
            crate::store::work_schema::query(repair.unwrap_or(predicate)),
            update,
        )
        .session(&mut *session)
        .await
        .map_err(classify_write)?;
    if advanced.matched_count != 1 {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let repair_receipt = match repair_receipt {
        Some(receipt) => {
            Some(receipt.with_guard(store.put_launch_repair_mint_guard(session, sandbox).await?))
        }
        None => None,
    };
    store
        .sandbox_events
        .insert_one(event_document(&saved_event).map_err(ApplyError::Domain)?)
        .session(&mut *session)
        .await
        .map_err(classify_sequence_write)?;
    crate::store::sandbox_usage::lifecycle_event(
        store,
        session,
        &saved_event,
        Some(expected_revision),
    )
    .await?;
    Ok(Receipt::SaveSandbox(
        saved_event,
        revival_receipt,
        repair_receipt,
    ))
}
