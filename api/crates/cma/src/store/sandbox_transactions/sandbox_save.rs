//! Commit one fenced Sandbox state transition with its ledger event.
use super::*;
use crate::store::retirement_stop_wake;
use layer2_core::sandbox::{agent_io::CommandRevivalAuthorization, store::SandboxStore, Sandbox};

pub(super) async fn fence_runtime_update(
    store: &MongoSandboxStore,
    request: &layer2_core::sandbox::SandboxRuntimeUpdateRequest,
    at: &str,
    session: &mut mongodb::ClientSession,
) -> Result<layer2_core::sandbox::AutomaticRuntimeUpdatePolicy, ApplyError> {
    use crate::store::settings_barrier::{self, Error};
    settings_barrier::fence_runtime_update_if(&store.budget_settings, session, |policy| {
        policy.admits(request, at)
    })
    .await
    .map_err(|error| match error {
        Error::Driver(error) => ApplyError::Driver(error),
        Error::Unreadable => ApplyError::Domain(SandboxStoreError::Unavailable(
            "automatic runtime update policy is unreadable".into(),
        )),
    })?
    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))
}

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
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    crate::store::native_retirement_action::preserve_custody(&aggregate, &current, sandbox)
        .map_err(ApplyError::Domain)?;
    current
        .validate_retirement_archive_successor(sandbox)
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    channel_reuse::require(store, &current, sandbox, session).await?;
    if revival.0.is_none() {
        if let Some(request) = current.newly_admitted_automatic_update(sandbox) {
            let release = revival
                .1
                .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
            let (lane, image) = store
                .managed_runtime_for_release(&current, release)
                .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
            if image != request.target_version {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            fence_runtime_update(store, request, event_at, session).await?;
            store
                .fence_released_admission(release, lane, session)
                .await
                .map_err(ApplyError::Domain)?;
        }
    }
    let revival_receipt =
        command_revival::fence(store, session, revival, sandbox, event_at, event).await?;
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
    let activation = crate::store::fresh_machine_origin::activate(
        store, &current, sandbox, event, event_at, session,
    )
    .await?;
    let sandbox = activation.as_ref().unwrap_or(sandbox);
    let retirement_due =
        retirement_stop_wake::retry_due(store, &aggregate, &current, sandbox, event, event_at);
    let mut adjusted = std::borrow::Cow::Borrowed(sandbox);
    if let Some(wake) = &retirement_due {
        wake.apply(adjusted.to_mut());
    }
    let sandbox = adjusted.as_ref();
    let mut fields = sandbox_replacement_fields(sandbox).map_err(ApplyError::Domain)?;
    let (origin_type, origin_launch_id, origin_operation_id) =
        sandbox_origin_fields(sandbox).map_err(ApplyError::Domain)?;
    fields.insert(
        "last_seq",
        signed(seq, "sandbox event sequence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
    );
    let mut update = crate::store::work_lease_update::replacement(fields);
    if aggregate.contains_key(retirement_stop_wake::LEASE_WAKE)
        && current.work.lease.as_ref().map(|lease| lease.fence)
            != sandbox.work.lease.as_ref().map(|lease| lease.fence)
    {
        update.push(doc! { "$unset": retirement_stop_wake::LEASE_WAKE });
    }
    let advanced = store
        .sandboxes
        .update_one(
            crate::store::work_schema::query(
                crate::store::work_publication::sandbox(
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
                .map_err(ApplyError::Domain)?,
            ),
            update,
        )
        .session(&mut *session)
        .await
        .map_err(classify_write)?;
    if advanced.matched_count != 1 {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    super::missing_runtime_stop_wake::after_resume(
        store, session, &current, sandbox, event_at, event,
    )
    .await?;
    let event = SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq,
        appended_at: event_at.to_owned(),
        kind: event.clone(),
    };
    store
        .sandbox_events
        .insert_one(event_document(&event).map_err(ApplyError::Domain)?)
        .session(&mut *session)
        .await
        .map_err(classify_sequence_write)?;
    crate::store::sandbox_usage::lifecycle_event(store, session, &event, Some(expected_revision))
        .await?;
    Ok(Receipt::SaveSandbox(
        event,
        revival_receipt,
        activation.is_some(),
        retirement_due.map(Box::new),
    ))
}
