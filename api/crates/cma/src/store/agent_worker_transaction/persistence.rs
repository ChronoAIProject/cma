//! Aggregate CAS and worktree writes inside the publication transaction.
use super::startup_open::{startup_attachment, startup_open_provenance};
use super::*;
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use layer2_core::sandbox::store::{
    AgentStartupClaim, AgentStartupPublication as StartupOutcome, AgentStartupReady,
};
use mongodb::ClientSession;

pub(super) async fn read_startup_witness(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    current: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<StartupOutcome, GuardedWriteError> {
    use super::prepared_replay::READY_WITNESS;
    use crate::store::{
        agent_log_codec, agent_log_segment_reads, agent_log_segments::admission::first_message,
    };
    let Ok(witness) = row.get_document(READY_WITNESS) else {
        return Ok(StartupOutcome::Unresolved);
    };
    let proof_bson = record_bson(proof).map_err(invalid_startup)?;
    let command_bson = record_bson(&claim.first_command).map_err(invalid_startup)?;
    let hold_bson = record_bson(&claim.first_command_hold).map_err(invalid_startup)?;
    if witness.get_str("operation_id").ok() != Some(&claim.lease.op_id)
        || witness.get_i64("originating_fence").ok()
            != i64::try_from(claim.lease.originating_fence()).ok()
        || witness.get("worktree_source")
            != Some(&record_bson(&claim.worktree).map_err(invalid_startup)?)
        || witness.get_str("owner_member").ok() != Some(&claim.lease.owner_member)
        || witness.get("receiver_epoch")
            != Some(&record_bson(&claim.receiver_epoch).map_err(invalid_startup)?)
        || witness.get_str("agent_created_at").ok() != Some(&claim.agent.created_at)
        || current.created_at != claim.agent.created_at
        || current.creation_fingerprint != claim.agent.creation_fingerprint
        || current.owner != claim.agent.owner
        || current.sandbox_id != claim.agent.sandbox_id
        || current.workspace_id != claim.agent.workspace_id
        || current.worktree_id != claim.agent.worktree_id
        || witness.get_str("open_request_sha256").ok() != Some(&proof.open_request_sha256)
        || witness.get("proof") != Some(&proof_bson)
        || witness.get("first_command") != Some(&command_bson)
        || witness.get("first_command_hold") != Some(&hold_bson)
        || !matches!(
            current.status,
            AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
        )
        || current.conversation.conversation_id.as_deref() != Some(&proof.conversation_id)
        || current.conversation.runtime_generation != Some(proof.runtime_generation)
    {
        return Ok(StartupOutcome::Superseded);
    }
    let Some(hierarchy) =
        super::prepared_open_ready::startup_hierarchy(store, current, session).await?
    else {
        return Ok(StartupOutcome::Unresolved);
    };
    let Some(provenance) = startup_open_provenance(claim) else {
        return Ok(StartupOutcome::Unresolved);
    };
    if witness.get("open_provenance") != Some(&record_bson(&provenance).map_err(invalid_startup)?)
        || row.get_document("runtime_attachment").ok()
            != Some(&startup_attachment(claim, proof, &provenance)?)
        || row.contains_key("startup_open_provenance")
        || row.contains_key("startup_open_payload")
        || row.contains_key(super::startup_open::RESOLVED_SKILLS)
    {
        return Ok(StartupOutcome::Unresolved);
    }
    if let Some(expected) = witness.get("resolved_skills") {
        if record_bson(&current.work.resolved_skills).map_err(invalid_startup)? != *expected {
            return Ok(StartupOutcome::Unresolved);
        }
    }
    let worktree = &hierarchy.worktree;
    if !super::prepared_open_ready::same_startup_parents(&hierarchy, claim)
        || worktree.status != layer2_core::sandbox::WorktreeStatus::Ready
        || worktree.path != proof.worktree_path
        || worktree.branch != proof.worktree_branch
        || worktree.base_commit != proof.worktree_base_commit
        || witness.get("worktree") != Some(&record_bson(worktree).map_err(invalid_startup)?)
    {
        return Ok(StartupOutcome::Unresolved);
    }
    let first = match first_message::command_witness(store, row, current, session).await {
        Ok(first) => first,
        Err(GuardedWriteError::Invalid(_)) => return Ok(StartupOutcome::Unresolved),
        Err(error) => return Err(error),
    };
    if first.receipt != claim.first_command || first.hold != claim.first_command_hold {
        return Ok(StartupOutcome::Unresolved);
    }
    if let Some(command) = &claim.first_command {
        let command_operation =
            super::startup_open::startup_command_operation(row, current, &claim.lease)
                .map_err(invalid_startup)?;
        if !first_message::release_matches(
            store,
            current,
            &claim.lease,
            command,
            &command_operation,
            session,
        )
        .await?
        {
            return Ok(StartupOutcome::Unresolved);
        }
    }
    if !startup_event_matches(store, current, witness, session).await? {
        return Ok(StartupOutcome::Unresolved);
    }
    let Some(logs) = witness.get("logs").and_then(|value| {
        mongodb::bson::deserialize_from_bson::<[AgentLogEntry; 2]>(value.clone()).ok()
    }) else {
        return Ok(StartupOutcome::Unresolved);
    };
    let claimed_head = claim.agent.conversation.last_seq;
    // Receipts written before the source head was recorded use the claim head.
    let source_head = match (
        witness.get("claim_log_head"),
        witness.get("source_log_head"),
    ) {
        (None, None) => claimed_head,
        (Some(Bson::Int64(claim_head)), Some(Bson::Int64(source_head)))
            if u64::try_from(*claim_head).ok() == Some(claimed_head)
                && source_head >= claim_head =>
        {
            u64::try_from(*source_head).map_err(invalid_startup)?
        }
        _ => return Ok(StartupOutcome::Unresolved),
    };
    if logs
        != super::prepared_replay::ready_logs(
            &claim.agent.id,
            source_head,
            proof,
            &logs[0].appended_at,
        )?
        || current.conversation.last_seq < logs[1].seq
    {
        return Ok(StartupOutcome::Unresolved);
    }
    if let Some(published) = agent_log_segment_reads::range_transaction(
        store,
        current,
        session,
        logs[0].seq - 1,
        logs[1].seq,
        false,
    )
    .await
    .map_err(startup_log_error)?
    {
        return Ok(if published == logs {
            StartupOutcome::Replayed
        } else {
            StartupOutcome::Unresolved
        });
    }
    for entry in logs {
        let actual = store
            .agent_log
            .find_one(doc! {"_id": agent_log_codec::log_id(&current.id, entry.seq)})
            .session(&mut *session)
            .await?
            .map(|row| agent_log_codec::read_entry(&row))
            .transpose()
            .map_err(invalid_startup)?;
        if actual.as_ref() != Some(&entry) {
            return Ok(StartupOutcome::Unresolved);
        }
    }
    Ok(StartupOutcome::Replayed)
}

pub(super) async fn append_startup_event(
    store: &MongoSandboxStore,
    agent: &Agent,
    at: &str,
    session: &mut ClientSession,
) -> Result<SandboxEvent, GuardedWriteError> {
    append_and_meter(
        store,
        session,
        &agent.sandbox_id,
        at.to_owned(),
        startup_event(agent),
        crate::store::sandbox_events::Metering::Unchanged,
    )
    .await
    .map_err(|error| match error {
        TransactionEventError::Driver(error) => error.into(),
        TransactionEventError::Domain(error) => invalid_startup(error),
    })
}

async fn startup_event_matches(
    store: &MongoSandboxStore,
    agent: &Agent,
    receipt: &Document,
    session: &mut ClientSession,
) -> Result<bool, GuardedWriteError> {
    use crate::store::sandbox_events::{event_id, read_event};
    let Some(event) = receipt
        .get("sandbox_event")
        .and_then(|value| mongodb::bson::deserialize_from_bson::<SandboxEvent>(value.clone()).ok())
    else {
        return Ok(false);
    };
    if event.sandbox_id != agent.sandbox_id || event.kind != startup_event(agent) {
        return Ok(false);
    }
    let actual = store
        .sandbox_events
        .find_one(doc! {"_id": event_id(&agent.sandbox_id, event.seq)})
        .session(session)
        .await?
        .map(|row| read_event(&row))
        .transpose()
        .map_err(invalid_startup)?;
    Ok(actual.as_ref() == Some(&event))
}

fn startup_event(agent: &Agent) -> layer2_core::sandbox::SandboxEventKind {
    layer2_core::sandbox::SandboxEventKind::AgentStatusChanged {
        agent_id: agent.id.clone(),
        from: AgentStatus::Starting,
        to: AgentStatus::Ready,
    }
}

pub(super) fn startup_log_error(error: TransactionLogError) -> GuardedWriteError {
    match error {
        TransactionLogError::Driver(error) => error.into(),
        TransactionLogError::Domain(error) => invalid_startup(error),
    }
}

fn invalid_startup(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}

pub(super) fn is_effect_free_workspace_wait_requeue(
    current: &Agent,
    mutation: &AgentWorkMutation,
) -> bool {
    // An ordinary wait is immediately due. A requeue after a confirmed abort may be delayed.
    current.status == AgentStatus::Starting
        && mutation.agent.status == AgentStatus::Starting
        && numbered_publication(current, mutation, MajorOpKind::StartAgent)
        && current.has_no_runtime_effects()
        && mutation.agent.work.ready_at >= mutation.appended_at
        && mutation.agent_logs.is_empty()
        && mutation.worktree.is_none()
        && mutation.sandbox_event.is_none()
}

pub(super) fn fence_publication_only_work_lease(
    filter: &mut Document,
    current: &Agent,
    mutation: &AgentWorkMutation,
) {
    if (numbered_publication(current, mutation, MajorOpKind::StartAgent)
        && current.has_no_runtime_effects())
        || (publishes_stop(current, mutation)
            && !current.has_no_runtime_effects()
            && current.work.receipts == mutation.agent.work.receipts)
    {
        filter.insert(
            "$expr",
            doc! {
                "$gt": [
                    { "$dateFromString": {
                        "dateString": "$work_lease_expires_at", "onError": null, "onNull": null,
                    }},
                    "$$NOW",
                ],
            },
        );
    }
}

pub(super) async fn advance_agent(
    store: &MongoSandboxStore,
    current_row: &Document,
    current: &Agent,
    next: &Agent,
    mutation: &AgentWorkMutation,
    integrity: mongodb::bson::Document,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let lease = current
        .work
        .lease
        .as_ref()
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let mut fields = agent_replacement_fields(next).map_err(ApplyError::Domain)?;
    crate::store::agent_conversation_store::carry_checkpoint_fields(
        current_row,
        current,
        next,
        &mut fields,
    )
    .map_err(ApplyError::Domain)?;
    fields.insert("agent_log_integrity_v1", integrity);
    fields.insert(
        "last_seq",
        signed(next.conversation.last_seq, "agent log sequence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
    );
    let mut filter = doc! {
        "_id": current.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": signed(mutation.expected_agent_revision, "agent revision")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
        "last_seq": signed(current.conversation.last_seq, "agent log sequence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "channel_history_seal": { "$exists": false },
        "work_lease_holder": &mutation.holder,
        "work_lease_fence": signed(mutation.fence, "agent work lease fence")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
        "work_lease_expires_at": &lease.expires_at,
        "work_next_fence": signed(current.work.next_fence, "agent work next fence")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
    };
    owner_stop::fence_live_lease(&mut filter, mutation);
    restart_ready::fence_live_lease(&mut filter, current);
    fence_publication_only_work_lease(&mut filter, current, mutation);
    let advanced = store
        .agents
        .update_one(filter, doc! { "$set": fields })
        .session(session)
        .await
        .map_err(classify_aggregate_write)?;
    if advanced.matched_count == 1 {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

pub(super) async fn advance_worktree(
    store: &MongoSandboxStore,
    current: &Worktree,
    next: &Worktree,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let agent_id = current
        .agent_id
        .as_ref()
        .map(|id| Bson::String(id.as_str().to_owned()))
        .unwrap_or(Bson::Null);
    let advanced = store
        .worktrees
        .update_one(
            doc! {
                "_id": current.id.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "workspace_id": current.workspace_id.as_str(),
                "sandbox_id": current.sandbox_id.as_str(),
                "owner": current.owner.as_str(),
                "name": &current.name,
                "status": record_bson(&current.status)
                    .map_err(SandboxStoreError::Corrupt)
                    .map_err(ApplyError::Domain)?,
                "revision": signed(current.revision, "worktree revision")
                    .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
                "record.path": &current.path,
                "record.branch": &current.branch,
                "record.base_commit": &current.base_commit,
                "record.agent_id": agent_id,
            },
            doc! { "$set": worktree_replacement_fields(next).map_err(ApplyError::Domain)? },
        )
        .session(session)
        .await
        .map_err(classify_aggregate_write)?;
    if advanced.matched_count == 1 {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

fn classify_aggregate_write(error: mongodb::error::Error) -> ApplyError {
    if is_duplicate_key(&error) {
        ApplyError::Domain(SandboxStoreError::Duplicate)
    } else {
        ApplyError::Driver(error)
    }
}

#[inline(never)]
pub(super) fn fence_retired_sandbox<'a>(
    store: &'a MongoSandboxStore,
    current: &'a Agent,
    current_worktree: &'a Worktree,
    entry_count: u64,
    mutation: &'a AgentWorkMutation,
    session: &'a mut mongodb::ClientSession,
) -> impl std::future::Future<Output = Result<(), ApplyError>> + Send + 'a {
    Box::pin(async move {
        let sandbox = store
            .sandboxes
            .find_one(doc! { "_id": current.sandbox_id.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .as_ref()
            .map(crate::store::sandboxes::read_sandbox)
            .transpose()
            .map_err(ApplyError::Domain)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let no_runtime_proof =
            layer2_core::sandbox::store::retiring_sandbox_process_is_absent(current, &sandbox);
        if publishes_stop(current, mutation)
            && !no_runtime_proof
            && layer2_core::sandbox::store::missing_runtime_stop_is_eligible(current, &sandbox)
            && !store.missing_runtime_stop_enabled
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        validate_agent_work_mutation_with_sandbox(
            current,
            current_worktree,
            entry_count,
            mutation,
            &sandbox,
        )
        .map_err(|error| contention::validation_error(current, mutation, error))?;
        // Serialize the no-runtime proof with any concurrent parent publication.
        let written = store
            .sandboxes
            .update_one(
                crate::store::work_schema::query(doc! {
                    "_id": sandbox.id.as_str(),
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "revision": signed(sandbox.revision, "retiring sandbox revision")
                        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
                }),
                doc! { "$inc": { "runtime_writer_claim_fence": 1_i64 } },
            )
            .session(&mut *session)
            .await
            .map_err(|error| {
                contention::phase(mutation, "retired_sandbox_fence", ApplyError::Driver(error))
            })?;
        if written.matched_count != 1 {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        Ok(())
    })
}

pub(super) fn numbered_publication(
    current: &Agent,
    mutation: &AgentWorkMutation,
    kind: MajorOpKind,
) -> bool {
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    current.operation_lease().is_some_and(|lease| {
        lease.op_kind == kind
            && lease.phase == OpExecPhase::Executing
            && lease.op_fence == current.operation_fence()
            && lease.op_fence == mutation.fence
            && lease.owner_member == mutation.holder
    })
}

pub(super) fn publishes_stop(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    current.status == AgentStatus::Stopping
        && mutation.agent.status == AgentStatus::Stopped
        && numbered_publication(current, mutation, MajorOpKind::StopAgent)
}

pub(super) fn binds_workspace(
    current: &Agent,
    tree: &Worktree,
    mutation: &AgentWorkMutation,
) -> bool {
    current.status == AgentStatus::Starting
        && numbered_publication(current, mutation, MajorOpKind::StartAgent)
        && tree.base_commit.is_empty()
        && mutation.worktree.as_ref().is_some_and(|next| {
            next.expected_revision == tree.revision && !next.worktree.base_commit.is_empty()
        })
}
