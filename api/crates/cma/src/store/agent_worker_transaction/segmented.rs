//! The original worker CAS and domain result join the shared log publication.
use super::*;
use crate::store::agent_log_segments::{
    publication,
    writer_commit::{self, AggregateUpdate, PublicationInput, Recorded},
};
use cma_core_store::guarded::{GuardedWriteError, TransitionOutcome};

pub(super) struct StartupReadyWrite<'a> {
    pub row: &'a Document,
    pub current: &'a Agent,
    pub next: &'a Agent,
    pub logs: &'a [AgentLogEntry; 2],
    pub witness: Document,
    pub attachment: Document,
    pub claim: &'a layer2_core::sandbox::store::AgentStartupClaim,
}

pub(super) async fn write_startup_ready(
    store: &MongoSandboxStore,
    write: StartupReadyWrite<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<TransitionOutcome, GuardedWriteError> {
    use crate::store::agent_log_integrity::AppendCapacity;
    use cma_core_store::agent_worker_transaction::{
        startup_readback::log_failure, startup_ready::READY_RECEIPT,
    };

    let StartupReadyWrite {
        row,
        current,
        next,
        logs,
        witness,
        attachment,
        claim,
    } = write;
    let mut fields = agent_replacement_fields(next).map_err(invalid_startup)?;
    crate::store::agent_conversation_store::carry_checkpoint_fields(
        row,
        current,
        next,
        &mut fields,
    )
    .map_err(invalid_startup)?;
    fields.insert(READY_RECEIPT, witness);
    fields.insert("runtime_attachment", attachment);
    let filter = super::prepared_open_ready::startup_write_filter(row, claim)?;
    let pinned = scope
        .update_one(
            &store.agents,
            filter.clone(),
            doc! {"$inc": {"agent_startup_claim_revision": 1_i64}},
        )
        .await?;
    if pinned.matched_count != 1 {
        return Ok(TransitionOutcome::Superseded);
    }
    if crate::store::agent_log_segments::read_format(row)
        .map_err(invalid_startup)?
        .is_some()
    {
        let operation = publication::PublicationIdentity {
            key: claim
                .lease
                .effect_keys(current.id.as_str())
                .supervisor_operation_key("publish_agent_ready")
                .to_string(),
            fingerprint: publication::request_digest(&(next, logs)).map_err(invalid_startup)?,
            appended_at: logs[0].appended_at.clone(),
        };
        writer_commit::publish_existing(
            store,
            scope,
            PublicationInput {
                operation: &operation,
                current,
                next,
                logs,
                capacity: AppendCapacity::Normal,
                result_digest: publication::result_digest(next).map_err(invalid_startup)?,
            },
            AggregateUpdate { fields, filter },
        )
        .await
        .map_err(log_failure)?;
        return Ok(TransitionOutcome::Applied);
    }

    super::super::agent_log_segments::admission::write_startup_legacy(
        store, scope, current, next, logs, fields, filter,
    )
    .await
}

pub(in crate::store) async fn write_startup_legacy(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    current: &Agent,
    next: &Agent,
    logs: &[AgentLogEntry],
    mut fields: Document,
    filter: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    use crate::store::agent_log_integrity::{AppendCapacity, IntegrityFailurePolicy};
    use cma_core_store::agent_worker_transaction::startup_readback::log_failure;
    let mut prior = Vec::new();
    let summary = crate::store::agent_log_integrity::scan_complete_log_with_policy(
        ScanCaller::UnknownCommitProof,
        store,
        &current.id,
        current.conversation.last_seq,
        session,
        IntegrityFailurePolicy::ReportOnly,
        |entry| {
            prior.push(entry);
            Ok(())
        },
    )
    .await
    .map_err(log_failure)?;
    let semantic = match summary.semantic() {
        Some(checkpoint) => checkpoint.clone(),
        None => {
            crate::store::agent_log_integrity::audit_checkpoint(store, current, &prior, session)
                .await
                .map_err(log_failure)?
        }
    }
    .after_append(logs, next)
    .map_err(invalid_startup)?;
    let prepared = prepare_append(
        current,
        &summary,
        logs,
        next.revision,
        semantic,
        if next.status == layer2_core::sandbox::AgentStatus::Failed {
            AppendCapacity::StopOrFailure
        } else {
            AppendCapacity::Normal
        },
    )
    .map_err(invalid_startup)?;
    fields.insert("agent_log_integrity_v1", prepared.integrity);
    fields.insert(
        "last_seq",
        i64::try_from(next.conversation.last_seq).map_err(invalid_startup)?,
    );
    let updated = store
        .agents
        .update_one(filter, doc! {"$set": fields})
        .session(&mut *session)
        .await?;
    if updated.matched_count != 1 {
        return Ok(TransitionOutcome::Superseded);
    }
    store
        .core()
        .insert_log_batch(&prepared.documents, session)
        .await
        .map_err(|error| match error {
            TransactionLogError::Driver(error) => error.into(),
            TransactionLogError::Domain(_) => invalid_startup("failed to append Agent startup log"),
        })?;
    Ok(TransitionOutcome::Applied)
}

fn invalid_startup(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}

pub(super) async fn publish(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    mutation: &AgentWorkMutation,
    scope: &mut TransactionScope<'_>,
) -> Result<Recorded, ApplyError> {
    publish_with(store, row, current, mutation, None, scope).await
}

pub(super) async fn publish_adopted(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    mutation: &AgentWorkMutation,
    prepared: &pending_adoption::Prepared,
    scope: &mut TransactionScope<'_>,
) -> Result<Recorded, ApplyError> {
    publish_with(store, row, current, mutation, Some(prepared), scope).await
}

async fn publish_with(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    mutation: &AgentWorkMutation,
    adoption: Option<&pending_adoption::Prepared>,
    scope: &mut TransactionScope<'_>,
) -> Result<Recorded, ApplyError> {
    let (mut next, mut logs) = final_agent_and_logs(current, mutation)?;
    super::super::agent_conversation_store::checkpoint::finish_published_text(
        row, current, &mut next, &mut logs,
    )
    .map_err(ApplyError::Domain)?;
    let operation = if let Some(prepared) = adoption {
        prepared.operation()
    } else {
        ordinary_identity(mutation)?
    };
    let lease = current
        .work
        .lease
        .as_ref()
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let mut fields = agent_replacement_fields(&next).map_err(ApplyError::Domain)?;
    super::super::agent_conversation_store::carry_checkpoint_fields(
        row,
        current,
        &next,
        &mut fields,
    )
    .map_err(ApplyError::Domain)?;
    let mut filter = doc! {
        "_id":current.id.as_str(),
        "revision":signed(mutation.expected_agent_revision,"worker revision").map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
        "work_lease_holder":&mutation.holder,
        "work_lease_fence":signed(mutation.fence,"worker fence").map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
        "work_lease_expires_at":&lease.expires_at,
        "work_next_fence":signed(current.work.next_fence,"next fence").map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
    };
    owner_stop::fence_live_lease(&mut filter, mutation);
    restart_ready::fence_live_lease(&mut filter, current);
    fence_publication_only_work_lease(&mut filter, current, mutation);
    let input = PublicationInput {
        operation: &operation,
        current,
        next: &next,
        logs: &logs,
        capacity: publication_capacity(current, mutation),
        result_digest: publication::result_digest(&next).map_err(ApplyError::Domain)?,
    };
    if let Some(prepared) = adoption {
        let captured =
            pending_adoption::capture_prepared(store, row, current, mutation, prepared, scope)
                .await?;
        prepared.fence_fields(&mut filter, &mut fields)?;
        return Ok(writer_commit::publish_prepared(
            store,
            scope,
            &captured,
            input,
            AggregateUpdate { filter, fields },
            Some((&prepared.bootstrap, &prepared.admission)),
        )
        .await?);
    }
    Ok(
        writer_commit::publish_existing(store, scope, input, AggregateUpdate { filter, fields })
            .await?,
    )
}

fn ordinary_identity(
    mutation: &AgentWorkMutation,
) -> Result<publication::PublicationIdentity, ApplyError> {
    // Bind the original submitted mutation, never a freshly read head or lease.
    let fingerprint = publication::request_digest(&(
        &mutation.agent,
        &mutation.agent_logs,
        &mutation.sandbox_event,
        mutation.worktree.as_ref().map(|v| &v.worktree),
        mutation.expected_agent_revision,
        &mutation.holder,
        mutation.fence,
        &mutation.appended_at,
    ))
    .map_err(ApplyError::Domain)?;
    Ok(publication::PublicationIdentity {
        key: format!("worker:{}", mutation.expected_agent_revision),
        fingerprint,
        appended_at: mutation.appended_at.clone(),
    })
}
