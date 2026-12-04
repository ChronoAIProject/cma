//! Conversation publication and capacity settlement share one atomic writer.
use super::*;
use layer2_core::agent_ownership::OwnershipToken;
use layer2_core::sandbox::{store::AgentMessageCheckpoint, AgentStatus, AgentUpdateOutcome};
use mongodb::bson::{Bson, Document, Timestamp};

#[cfg(test)]
pub(super) async fn apply_mutation(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    mutation: &AgentConversationMutation,
    session: &mut mongodb::ClientSession,
) -> Result<ConversationReceipt, ApplyError> {
    apply_mutation_with_capacity(caller, store, mutation, session, None, None, true).await
}

pub(super) fn reconcile_unknown_commit_boxed(
    store: MongoSandboxStore,
    receipt: ConversationReceipt,
    previous_revision: u64,
    writer: &'static str,
    snapshot_time: Timestamp,
    error: mongodb::error::Error,
) -> futures_util::future::BoxFuture<'static, Result<Vec<AgentLogEntry>, SandboxStoreError>> {
    Box::pin(async move {
        let commit_error = error.to_string();
        let unresolved_error = commit_error.clone();
        wait_for_reconciliation("agent conversation commit", async move {
            if reconcile_conversation_after_commit(&store, &receipt, snapshot_time).await? {
                crate::telemetry::work::admission_writer_committed(
                    &receipt.agent,
                    previous_revision,
                    &receipt.logs,
                    writer,
                    "reconciled",
                );
                publish_work(&store, &receipt.logs, "reconciled");
                Ok(receipt.logs)
            } else {
                Err(SandboxStoreError::Unavailable(format!(
                    "agent conversation commit remained unknown: {unresolved_error}"
                )))
            }
        })
        .await
        .map_err(|deadline| {
            SandboxStoreError::Unavailable(format!("{deadline}; ambiguous commit: {commit_error}"))
        })?
    })
}

pub(in crate::store) async fn apply_mutation_with_capacity(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    mutation: &AgentConversationMutation,
    session: &mut mongodb::ClientSession,
    capacity: Option<&layer2_core::sandbox::store::AgentConversationCapacitySettlement>,
    exact_checkpoint: Option<&layer2_core::sandbox::store::AgentMessageCheckpoint>,
    synthesize_published_text: bool,
) -> Result<ConversationReceipt, ApplyError> {
    let current_row = crate::store::stale_turns::find_with_proof_budget(
        &store.agents,
        doc! { "_id": mutation.agent.id.as_str() },
        session,
        false,
    )
    .await
    .map_err(ApplyError::Driver)?
    .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let current = read_agent(&current_row).map_err(ApplyError::Domain)?;
    before(store, &current, mutation, session).await?;
    // These alternative proof futures are large in debug builds. Keep their
    // state off the nested Trigger/conversation publication stack.
    let summary = scoped::adoption::trusted_summary_boxed(
        exact_checkpoint.is_some(),
        store,
        &current,
        &current_row,
        caller,
        session,
    )
    .await?;
    let (actual_last_seq, latest_turn, log_summary, semantic) = match summary {
        Some(summary) => {
            let semantic = summary.semantic().cloned().ok_or_else(|| {
                ApplyError::Domain(SandboxStoreError::Corrupt(
                    "trusted Agent log metadata has no semantic checkpoint".into(),
                ))
            })?;
            (
                summary.entry_count(),
                semantic.latest_turn(),
                summary,
                semantic,
            )
        }
        None if exact_checkpoint.is_some() => {
            // The stale-turn proof budget cannot authorize a full-log audit.
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        None => {
            let mut entries = Vec::new();
            let summary = scoped::adoption::scan_complete_log_boxed(
                caller,
                store,
                &mutation.agent.id,
                current.conversation.last_seq,
                session,
                &mut entries,
            )
            .await?;
            let semantic =
                scoped::adoption::audit_checkpoint_boxed(store, &current, &entries, session)
                    .await?;
            (
                summary.entry_count(),
                semantic.latest_turn(),
                summary,
                semantic,
            )
        }
    };
    if let Some(proof) = capacity {
        proof
            .validate_snapshot(
                &current,
                checkpoint::read(&current_row)
                    .map_err(ApplyError::Domain)?
                    .as_ref(),
            )
            .map_err(ApplyError::Domain)?;
        let refused = proof
            .refused()
            .iter()
            .map(|entry| {
                mongodb::bson::RawDocumentBuf::try_from(&crate::store::agent_log::log_document(
                    entry,
                )?)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(ApplyError::Domain)?;
        match crate::store::agent_log_integrity::ensure_append_capacity(
            &log_summary,
            &refused,
            AppendCapacity::Normal,
        ) {
            Err(SandboxStoreError::AgentLogCapacityExceeded) => {}
            Ok(()) => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
            Err(error) => return Err(ApplyError::Domain(error)),
        }
    } else {
        validate_mutation(&current, actual_last_seq, mutation).map_err(ApplyError::Domain)?;
    }
    cleanup_admission::require(&current_row, &current, mutation).map_err(ApplyError::Domain)?;
    let mut logs = conversation_logs(mutation).map_err(ApplyError::Domain)?;
    let mut derived = None;
    if synthesize_published_text
        && current.conversation.active_turn != mutation.agent.conversation.active_turn
    {
        let mut output = mutation.clone();
        let count = logs.len();
        checkpoint::finish_published_text(&current_row, &current, &mut output.agent, &mut logs)
            .map_err(ApplyError::Domain)?;
        if logs.len() > count {
            output.agent_logs = logs.iter().map(|entry| entry.kind.clone()).collect();
            derived = Some(output);
        }
    }
    let mutation = derived.as_ref().unwrap_or(mutation);

    let semantic = semantic
        .after_append(&logs, &mutation.agent)
        .map_err(ApplyError::Domain)?;
    let integrity = prepare_append(
        &current,
        &log_summary,
        &logs,
        mutation.agent.revision,
        semantic,
        if capacity.is_some() || derived.is_some() {
            AppendCapacity::StopOrFailure
        } else {
            AppendCapacity::Normal
        },
    )
    .map_err(ApplyError::Domain)?;

    let command_dispatch = scoped::adoption::bind_domain_boxed(
        store,
        &current,
        latest_turn,
        mutation,
        capacity.is_some(),
        session,
    )
    .await?;
    replace_agent(
        store,
        (&current, &current_row),
        mutation,
        integrity.integrity,
        exact_checkpoint,
        session,
    )
    .await?;
    if exact_checkpoint.is_none() {
        checkpoint::carry(store, &current_row, &current, &mutation.agent, session).await?;
    }
    insert_logs(store, &integrity.documents, session).await?;
    crate::store::suggestions::enqueue(store, &mutation.agent, &logs, session).await?;
    Ok(ConversationReceipt {
        segmented: None,
        command_dispatch,
        agent: mutation.agent.clone(),
        logs,
    })
}

// These domain helpers perform no transaction lifecycle operation. The audited
// segmented adapter calls them inside the caller's exclusive scope.
pub(in crate::store) async fn before(
    store: &MongoSandboxStore,
    current: &Agent,
    mutation: &AgentConversationMutation,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    store
        .fence_agent_effect_transaction(&mutation.agent.id, session)
        .await
        .map_err(|error| match error {
            crate::store::agent_ownership::FenceError::Domain(error) => ApplyError::Domain(error),
            crate::store::agent_ownership::FenceError::Driver(error) => ApplyError::Driver(error),
        })?;
    // Command reservation also writes this Agent, so this transaction cannot
    // miss a concurrently admitted message and then take its idle boundary.
    if mutation.is_managed_context_admission() && store.agent_commands.find_one(doc! {
        "agent_id": mutation.agent.id.as_str(), "status": {"$nin": ["completed", "failed", "cancelled", "interrupted"]}
    }).session(&mut *session).await.map_err(ApplyError::Driver)?.is_some() {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    crate::store::trigger_first_messages::require_mutation(store, current, mutation, session)
        .await
        .map_err(ApplyError::Domain)?;
    Ok(())
}

pub(in crate::store) fn require_cleanup(
    row: &mongodb::bson::Document,
    current: &Agent,
    mutation: &AgentConversationMutation,
) -> Result<(), ApplyError> {
    cleanup_admission::require(row, current, mutation).map_err(ApplyError::Domain)
}

pub(in crate::store) async fn bind_domain(
    store: &MongoSandboxStore,
    current: &Agent,
    latest_turn: Option<u64>,
    mutation: &AgentConversationMutation,
    capacity: bool,
    session: &mut mongodb::ClientSession,
) -> Result<Option<layer2_core::sandbox::agent_io::CommandDispatch>, ApplyError> {
    if !capacity {
        admission::validate_and_fence(store, current, mutation, session).await?;
    }
    crate::store::budget::apply(store, current, mutation, session).await?;
    let command_dispatch =
        crate::store::agent_commands::binding::bind(store, current, latest_turn, mutation, session)
            .await
            .map_err(|error| match error {
                crate::store::agent_commands::ApplyError::Domain(error) => {
                    ApplyError::Domain(crate::store::agent_commands::binding::domain_error(error))
                }
                crate::store::agent_commands::ApplyError::Driver(error) => {
                    ApplyError::Driver(error)
                }
            })?;
    Ok(command_dispatch)
}

fn saved_checkpoint_lease<'a>(row: &'a Document, update_id: &str) -> Option<&'a Bson> {
    row.get_document(checkpoint::LEASE_FIELD)
        .ok()
        .filter(|record| record.get_str("update_id").ok() == Some(update_id))
        .and_then(|record| record.get("lease"))
}

pub(super) fn checkpoint_lease_record(row: &Document, update_id: &str) -> Document {
    let lease = saved_checkpoint_lease(row, update_id)
        .or_else(|| row.get("op_lease"))
        .unwrap_or(&Bson::Null);
    doc! {"update_id": update_id, "lease": lease}
}

#[derive(Clone, Copy)]
pub(in crate::store) struct ReplayAuthority<'a> {
    pub expected: &'a Agent,
    pub capacity: bool,
    pub repair_anchor: bool,
}

pub(in crate::store) fn require_checkpoint_replay(
    authority: ReplayAuthority<'_>,
    actual: &Agent,
    row: &Document,
    saved: &AgentMessageCheckpoint,
    request: &AgentMessageCheckpoint,
) -> Result<(), SandboxStoreError> {
    let expected = authority.expected;
    let current_lease = row.get("op_lease").unwrap_or(&Bson::Null);
    let same_lease = match saved_checkpoint_lease(row, &saved.update_id) {
        Some(saved_lease) => saved_lease == current_lease,
        // Older checkpoints have no saved lease. Historical rows have no
        // operation document. A settled operation must still match the
        // originating Agent's durable fence.
        None => match current_lease {
            Bson::Null => expected.operation_fence() == 0 && expected.operation_lease().is_none(),
            Bson::Document(settled) if settled.len() == 1 && expected.operation_fence() > 0 => {
                let captured = expected.operation_fence();
                match settled.get("op_fence") {
                    Some(Bson::Int64(fence)) => u64::try_from(*fence) == Ok(captured),
                    Some(Bson::Int32(fence)) => u64::try_from(*fence) == Ok(captured),
                    _ => false,
                }
            }
            _ => false,
        },
    };
    if !same_lease
        || expected.id != actual.id
        || expected.created_at != actual.created_at
        || expected.creation_key != actual.creation_key
        || expected.creation_fingerprint != actual.creation_fingerprint
        || expected.work.next_fence != actual.work.next_fence
        || expected.status != actual.status
        || !(actual.status.is_live()
            || (authority.capacity && actual.status == AgentStatus::Failed))
        || expected.requested_stop_reason != actual.requested_stop_reason
        || expected.conversation.conversation_id != actual.conversation.conversation_id
        || expected.conversation.runtime_generation != actual.conversation.runtime_generation
        || expected.conversation.turn_timeout != actual.conversation.turn_timeout
        || expected.conversation.active_turn != actual.conversation.active_turn
        || !(saved.matches(actual)
            || (authority.repair_anchor && saved.reanchored(actual).as_ref() == Some(request)))
        || (!request.outcome.turn_closed
            && actual
                .conversation
                .turn_timeout
                .as_ref()
                .is_some_and(|timeout| timeout.blocks_dispatch()))
        || (request.outcome.turn_closed && request.after_seq != actual.conversation.last_seq)
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

pub(super) async fn require_current_replay(
    store: &MongoSandboxStore,
    id: &AgentId,
    authority: Option<ReplayAuthority<'_>>,
    owner: Option<&OwnershipToken>,
    next: &AgentMessageCheckpoint,
) -> Result<(), SandboxStoreError> {
    if authority.is_none() && store.agent_ownership.is_none() {
        return Ok(());
    }
    let unavailable =
        |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
    let mut session = store.client.start_session().await.map_err(unavailable)?;
    let mut scope = TransactionScope::start(&mut session)
        .await
        .map_err(unavailable)?;
    let result = async {
        scoped::fence_checkpoint_writer(store, id, owner, &mut scope)
            .await
            .map_err(crate::store::agent_ownership::FenceError::into_store)?;
        if let Some(authority) = authority {
            let row = scope
                .find_one(&store.agents, doc! {"_id": id.as_str()})
                .await
                .map_err(unavailable)?
                .ok_or(SandboxStoreError::NotFound)?;
            let actual = read_agent(&row)?;
            let saved = checkpoint::read(&row)?.ok_or(SandboxStoreError::Conflict)?;
            require_checkpoint_replay(authority, &actual, &row, &saved, next)?;
            replay_at_anchor(Some(&saved), next, authority.repair_anchor)?
                .ok_or(SandboxStoreError::Conflict)?;
        }
        Ok(())
    }
    .await;
    // This transaction only checks authority. Its fence writes need no publication.
    let _ = scope.release().abort_guarded().await;
    result
}

pub(in crate::store) fn replay(
    actual: Option<&AgentMessageCheckpoint>,
    next: &AgentMessageCheckpoint,
) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError> {
    match actual.filter(|value| value.update_id == next.update_id) {
        Some(recorded)
            if recorded.update_fingerprint == next.update_fingerprint
                && recorded.native_conversation_id == next.native_conversation_id
                && recorded.runtime_generation == next.runtime_generation
                && recorded.active_turn == next.active_turn
                && recorded.output == next.output
                && recorded.outcome == next.outcome =>
        {
            Ok(Some(recorded.outcome.clone()))
        }
        Some(_) => Err(SandboxStoreError::Conflict),
        None => Ok(None),
    }
}

pub(in crate::store) fn replay_at_anchor(
    actual: Option<&AgentMessageCheckpoint>,
    next: &AgentMessageCheckpoint,
    require_anchor: bool,
) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError> {
    if require_anchor && actual.is_none_or(|value| value.after_seq < next.after_seq) {
        return Ok(None);
    }
    replay(actual, next)
}

pub(super) async fn reconcile_checkpoint(
    store: &MongoSandboxStore,
    identity: (&AgentId, Option<&Agent>, Option<&OwnershipToken>),
    next: &AgentMessageCheckpoint,
    snapshot_time: Timestamp,
    require_anchor: bool,
    capacity: Option<&layer2_core::sandbox::store::AgentConversationCapacitySettlement>,
    publication: Option<&ConversationReceipt>,
) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError> {
    let (id, expected, owner) = identity;
    let authority = expected.map(|expected| ReplayAuthority {
        expected,
        capacity: capacity.is_some(),
        repair_anchor: require_anchor,
    });
    let mut session = snapshot_session(store, Some(snapshot_time)).await?;
    let row = store
        .agents
        .find_one(doc! { "_id": id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let Some(row) = row else {
        return Ok(None);
    };
    let agent = read_agent(&row)?;
    let actual = checkpoint::read(&row)?;
    if let (Some(authority), Some(saved)) = (
        authority,
        actual
            .as_ref()
            .filter(|saved| saved.update_id == next.update_id),
    ) {
        require_checkpoint_replay(authority, &agent, &row, saved, next)?;
    }
    if super::super::agent_log_segments::read_format(&row)?.is_some()
        && actual.as_ref() != Some(next)
    {
        return Ok(None);
    }
    if let Some(receipt) = publication {
        if actual.as_ref() != Some(next)
            || !reconcile_conversation_snapshot(store, receipt, &mut session).await?
        {
            return Ok(None);
        }
    }
    if let Some(proof) = capacity {
        let receipt = ConversationReceipt {
            segmented: None,
            command_dispatch: None,
            agent: proof.mutation().agent.clone(),
            logs: proof.checkpoint().outcome.appended.clone(),
        };
        if actual.as_ref() != Some(proof.checkpoint())
            || !capacity_prefix::matches(&row, proof)?
            || (publication.is_none()
                && !reconcile_conversation_snapshot(store, &receipt, &mut session).await?)
        {
            return Ok(None);
        }
    }
    let outcome = replay_at_anchor(actual.as_ref(), next, require_anchor)?;
    if outcome.is_some() {
        require_current_replay(store, id, authority, owner, next).await?;
    }
    Ok(outcome)
}
