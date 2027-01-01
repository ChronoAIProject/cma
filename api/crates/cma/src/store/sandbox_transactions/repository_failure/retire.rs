use super::*;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::store::agent_log_segments::transaction_scope::{RetirementScope, TransactionScope};

pub(in crate::store) struct PreparedRepositoryRetirement {
    sandbox: Sandbox,
    operation: LifecycleRecord,
    agent_id: Option<String>,
    now_ms: i64,
    retire_id: String,
    failure: String,
}

pub(in crate::store) async fn settle(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    before: &Workspace,
    failed: &Workspace,
    runtime: &RepositoryPreparationRuntime,
    at: &str,
) -> Result<Option<RetirementOutcome>, ApplyError> {
    let Some(prepared) = scope
        .prepare_repository_retirement(store, before, failed, runtime, at)
        .await?
    else {
        return Ok(None);
    };
    let PreparedRepositoryRetirement {
        sandbox,
        now_ms,
        retire_id,
        ..
    } = &prepared;
    let outcome = super::super::atomic_retire::seal_in_transaction(
        store,
        scope,
        &RetireRequest {
            sandbox_id: &sandbox.id,
            owner: &sandbox.owner,
            op_id: retire_id,
            member: store
                .agent_manager_instance
                .as_deref()
                .unwrap_or("repository-failure"),
            now_ms: *now_ms,
        },
    )
    .await?;
    if !matches!(outcome, RetirementOutcome::Sealed(_)) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }

    scope.finish_repository_retirement(store, prepared).await?;
    Ok(Some(outcome))
}

pub(in crate::store) async fn prepare_repository_retirement(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    before: &Workspace,
    failed: &Workspace,
    runtime: &RepositoryPreparationRuntime,
    at: &str,
) -> Result<Option<PreparedRepositoryRetirement>, ApplyError> {
    let Some(failure) = failed
        .failed
        .as_ref()
        .filter(|reason| reason.class.starts_with("repository_"))
    else {
        return Ok(None);
    };
    if before.status != WorkspaceStatus::Preparing
        || !before.is_initial_preparation()
        || before.ready_at.is_some()
        || before.origin != (WorkspaceOrigin::SandboxProfile { index: 0 })
        || !matches!(
            before.source,
            WorkspaceSource::RepositorySnapshot { .. }
                | WorkspaceSource::PublicRepositorySnapshot { .. }
        )
        || failed.status != WorkspaceStatus::Failed
    {
        return Ok(None);
    }

    let Some(parent) = find(
        &store.sandboxes,
        doc! {"_id": before.sandbox_id.as_str()},
        session,
    )
    .await?
    else {
        return Ok(None);
    };
    let sandbox = read_sandbox(&parent).map_err(ApplyError::Domain)?;
    let SandboxOrigin::Lifecycle { operation_id } = &sandbox.origin else {
        return Ok(None);
    };
    if !same_allocation(&sandbox, before, runtime) {
        tracing::debug!("Repository failure cleanup skipped: allocation authority changed");
        return Ok(None);
    }

    let database = store.client.database(&store.sandboxes.namespace().db);
    let operations = database.collection::<LifecycleRecord>(COLLECTION);
    let Some(operation) = operations
        .find_one(doc! {
            "_id": operation_id,
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "owner": sandbox.owner.as_str(),
            "$or": [{"sandbox_id": sandbox.id.as_str()}, {"sandbox_id": Bson::Null}],
            "status": {"$in": ["queued", "running", "waiting_for_connection"]},
        })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
    else {
        return Ok(None);
    };
    if !original_repository_task(&operation, before)
        || !original_allocation(store, &sandbox, &operation, session).await?
        || has_other_authority(store, before, session).await?
    {
        tracing::debug!(
            "Repository failure cleanup skipped: original operation lacks exclusive custody"
        );
        return Ok(None);
    }
    let Some(agent_id) = fence_starting_hierarchy(store, before, &operation, session).await? else {
        tracing::debug!(
            "Repository failure cleanup skipped: Agent or worktree may have other work"
        );
        return Ok(None);
    };

    let now_ms = layer2_core::seconds_from_rfc3339(at)
        .and_then(|seconds| seconds.checked_mul(1_000))
        .and_then(|millis| i64::try_from(millis).ok())
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let retire_id = format!("repository-retire:{operation_id}");

    Ok(Some(PreparedRepositoryRetirement {
        sandbox,
        operation,
        agent_id,
        now_ms,
        retire_id,
        failure: format!("{}: {}", failure.class, failure.detail),
    }))
}

pub(in crate::store) async fn finish_repository_retirement(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    prepared: PreparedRepositoryRetirement,
) -> Result<(), ApplyError> {
    let PreparedRepositoryRetirement {
        sandbox,
        operation,
        agent_id,
        failure,
        ..
    } = prepared;
    let operation_id = &operation.id;
    let database = store.client.database(&store.sandboxes.namespace().db);
    let operations = database.collection::<LifecycleRecord>(COLLECTION);
    // The operation and the teardown obligation commit together. A restart
    // cannot lose the original error or resume provisioning this operation.
    let changed = operations
        .update_one(
            doc! { "$and": [
                operation.claim_snapshot_filter(),
                { "_id": operation_id, "owner": sandbox.owner.as_str(),
                  "sandbox_id": operation.sandbox_id.as_deref(),
                  "document_schema_version": DOCUMENT_SCHEMA_VERSION },
            ] },
            doc! { "$set": {
                "status": "failed", "phase": "failed", "error": failure,
                "sandbox_id": sandbox.id.as_str(), "agent_id": agent_id,
                "connection": Bson::Null, "lease_token": Bson::Null, "lease_expires_at": Bson::Null,
                "updated_at": DateTime::now(),
            }, "$unset": { "op_lease.holder": "", "op_lease.member_bound": "" } },
        )
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if changed.matched_count != 1 {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok(())
}
