//! Conversation publication and capacity settlement share one atomic writer.
use super::*;
use layer2_core::agent_ownership::OwnershipToken;
use layer2_core::sandbox::{store::AgentMessageCheckpoint, AgentUpdateOutcome};
use mongodb::bson::{Document, Timestamp};
use mongodb::options::ReadConcern;

#[cfg(test)]
pub(super) async fn apply_mutation(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    mutation: &AgentConversationMutation,
    session: &mut mongodb::ClientSession,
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
    apply_mutation_with_capacity(
        caller,
        store,
        (current, current_row),
        mutation,
        session,
        None,
        None,
        true,
    )
    .await
}

pub(super) fn reconcile_unknown_commit_boxed(
    store: MongoSandboxStore,
    receipt: ConversationReceipt,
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
                    receipt.agent.revision - 1,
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
    observed: (Agent, Document),
    mutation: &AgentConversationMutation,
    session: &mut mongodb::ClientSession,
    capacity: Option<&layer2_core::sandbox::store::AgentConversationCapacitySettlement>,
    exact_checkpoint: Option<checkpoint::Publication<'_>>,
    synthesize_published_text: bool,
) -> Result<ConversationReceipt, ApplyError> {
    let (current, current_row) = observed;
    before(store, &current, mutation, session).await?;
    // These alternative proof futures are large in debug builds. Keep their
    // state off the nested Trigger/conversation publication stack.
    let settlement = matches!(
        exact_checkpoint,
        Some(checkpoint::Publication::Settlement(_))
    );
    let log_summary = scoped::adoption::publication_summary_boxed(
        settlement,
        store,
        &current,
        &current_row,
        caller,
        session,
    )
    .await?;
    let semantic = log_summary.semantic().cloned().ok_or_else(|| {
        ApplyError::Domain(SandboxStoreError::Corrupt(
            "trusted Agent log metadata has no semantic checkpoint".into(),
        ))
    })?;
    let actual_last_seq = log_summary.entry_count();
    let latest_turn = semantic.latest_turn();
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
        .await?;
    validate_preconditions(store, current, mutation, session).await
}

pub(in crate::store) async fn validate_preconditions(
    store: &MongoSandboxStore,
    current: &Agent,
    mutation: &AgentConversationMutation,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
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
    if mutation.answers_approval()
        && !crate::store::guild_launch::start::answerable(store, current, session)
            .await
            .map_err(command_error)?
    {
        // Final: the command that carried the answer fails instead of
        // waiting at the head of the queue for a retry that cannot succeed.
        return Err(ApplyError::Domain(SandboxStoreError::AuthorityEnded));
    }
    let command_dispatch =
        crate::store::agent_commands::binding::bind(store, current, latest_turn, mutation, session)
            .await
            .map_err(command_error)?;
    Ok(command_dispatch)
}

fn command_error(error: crate::store::agent_commands::ApplyError) -> ApplyError {
    use crate::store::agent_commands::{binding::domain_error, ApplyError as CommandError};
    match error {
        CommandError::Domain(error) => ApplyError::Domain(domain_error(error)),
        CommandError::Driver(error) => ApplyError::Driver(error),
    }
}

pub(in crate::store) use cma_core_store::conversation_checkpoint_replay::{
    checkpoint_lease_record, replay, replay_at_anchor, require_checkpoint_replay, ReplayAuthority,
};

pub(super) use super::admission::require_current_replay;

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
