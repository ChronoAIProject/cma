//! Ordinary publication in the root's exclusive snapshot transaction.
//! Raw session access stays inside this audited adapter. Domain helpers invoked
//! here never start, restart, commit or abort a transaction.
use super::{
    capture, publication, read_format,
    transaction_scope::TransactionScope,
    writer_commit::{self, AggregateUpdate, PublicationInput},
    writer_plan,
};
use crate::store::{
    agent_conversation_store::{self as domain, ApplyError, ConversationReceipt},
    agent_log_integrity::AppendCapacity,
    agent_log_telemetry::ScanCaller,
    agents::{agent_replacement_fields, read_agent},
    sandbox_mongo::MongoSandboxStore,
};
use layer2_core::sandbox::{
    store::{
        AgentConversationCapacitySettlement, AgentConversationMutation, AgentMessageCheckpoint,
        SandboxStoreError,
    },
    Agent, AgentLogEntry, AgentStatus,
};
use mongodb::bson::doc;

pub(in crate::store) mod adoption;
pub(in crate::store) mod checkpoint;

pub(in crate::store) enum PublicationSource {
    Conversation,
    Checkpoint,
    StaleTurn,
    TurnPolicy,
}

pub(in crate::store) async fn fence_checkpoint_writer(
    store: &MongoSandboxStore,
    id: &layer2_core::AgentId,
    scope: &mut TransactionScope<'_>,
) -> Result<(), crate::store::agent_ownership::FenceError> {
    store
        .fence_agent_effect_transaction(id, scope.session())
        .await
}

pub(in crate::store) fn require_checkpoint_replay_agent(
    expected: &Agent,
    actual: &Agent,
    saved: &AgentMessageCheckpoint,
    request: &AgentMessageCheckpoint,
) -> Result<(), SandboxStoreError> {
    if expected.id != actual.id
        || expected.created_at != actual.created_at
        || expected.creation_key != actual.creation_key
        || expected.creation_fingerprint != actual.creation_fingerprint
        || expected.operation_fence() != actual.operation_fence()
        || expected.operation_lease() != actual.operation_lease()
        || expected.status != actual.status
        || !actual.status.is_live()
        || expected.requested_stop_reason != actual.requested_stop_reason
        || expected.conversation.conversation_id != actual.conversation.conversation_id
        || expected.conversation.runtime_generation != actual.conversation.runtime_generation
        || expected.conversation.turn_timeout != actual.conversation.turn_timeout
        || expected.conversation.active_turn != actual.conversation.active_turn
        || !saved.matches(actual)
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

pub(in crate::store) async fn fence_checkpoint_replay(
    store: &MongoSandboxStore,
    expected: &Agent,
    next: &AgentMessageCheckpoint,
    reanchor: bool,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let row = scope
        .find_one(&store.agents, doc! {"_id": expected.id.as_str()})
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let saved = domain::checkpoint::read(&row).map_err(ApplyError::Domain)?;
    let Some(saved) = saved.filter(|receipt| {
        receipt.update_id == next.update_id && (!reanchor || receipt.after_seq >= next.after_seq)
    }) else {
        return Ok(());
    };
    let actual = read_agent(&row).map_err(ApplyError::Domain)?;
    require_checkpoint_replay_agent(expected, &actual, &saved, next).map_err(ApplyError::Domain)?;
    // Write the observed Agent row so preemption and replay cannot both win.
    domain::checkpoint::write_metadata(
        store,
        &actual,
        &row,
        doc! {"$inc": {"agent_message_replay_fence": 1_i64}},
        scope.session(),
    )
    .await
}

pub(in crate::store) struct RetirementPublication<'a> {
    pub current: &'a Agent,
    pub next: &'a Agent,
    pub logs: &'a [AgentLogEntry],
    pub lease: mongodb::bson::Document,
}

/// Preempt a segmented child and append its terminal batch inside the
/// caller's retirement transaction. The returned fence and cursor authorize
/// downstream settlement in that same scope.
#[allow(dead_code, reason = "Published before the B5 retirement caller")]
pub(in crate::store) async fn publish_retirement(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    retirement: RetirementPublication<'_>,
) -> Result<(u64, u64), crate::store::agent_log_integrity::TransactionLogError> {
    use crate::store::agent_log_integrity::TransactionLogError;
    use cma_am_mongo_primitives::guarded::{
        preempt_with_fence, GuardedWriteError, PreemptionOutcome,
    };
    use layer2_core::{sandbox::AgentLogKind, DeterministicKeyTree};

    let RetirementPublication {
        current,
        next,
        logs,
        lease,
    } = retirement;
    let terminal = logs
        .last()
        .filter(|entry| {
            entry.agent_id == current.id
                && entry.seq == next.conversation.last_seq
                && matches!(entry.kind, AgentLogKind::Deleted)
        })
        .ok_or(SandboxStoreError::Conflict)?;
    if next.status != AgentStatus::Deleted || next.conversation.active_turn.is_some() {
        return Err(SandboxStoreError::Conflict.into());
    }
    let op_id = lease
        .get_str("op_id")
        .ok()
        .filter(|id| !id.is_empty())
        .ok_or(SandboxStoreError::Conflict)?
        .to_owned();
    let captured = capture::capture_transaction(store, current, scope).await?;
    if captured.format() != super::capture::CapturedFormat::Segmented {
        return Err(SandboxStoreError::Conflict.into());
    }
    let outcome = preempt_with_fence(
        &store.agents,
        scope.session(),
        current.id.as_str(),
        lease,
        doc! {},
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Mongo(error) => TransactionLogError::Driver(error),
        GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail).into(),
    })?;
    let PreemptionOutcome::Applied { fence } = outcome else {
        return Err(SandboxStoreError::Conflict.into());
    };
    let operation = publication::PublicationIdentity {
        key: DeterministicKeyTree::new(current.id.as_str(), &op_id, fence)
            .supervisor_operation_key("agent_retirement_log")
            .as_str()
            .to_owned(),
        fingerprint: publication::request_digest(&(
            op_id,
            current.revision,
            current.conversation.last_seq,
            logs,
        ))?,
        appended_at: terminal.appended_at.clone(),
    };
    let fence_value = i64::try_from(fence).map_err(|_| SandboxStoreError::Conflict)?;
    writer_commit::publish_captured(
        store,
        scope,
        &captured,
        PublicationInput {
            operation: &operation,
            current,
            next,
            logs,
            capacity: AppendCapacity::Delete,
            result_digest: publication::result_digest(&(next, logs))?,
        },
        AggregateUpdate {
            filter: doc! {"op_lease.op_fence":fence_value},
            fields: agent_replacement_fields(next)?,
        },
    )
    .await?;
    Ok((fence, terminal.seq))
}

pub(in crate::store) async fn apply(
    source: PublicationSource,
    store: &MongoSandboxStore,
    mutation: &AgentConversationMutation,
    capacity: Option<&AgentConversationCapacitySettlement>,
    checkpoint: Option<&AgentMessageCheckpoint>,
    adoption: Option<&adoption::Prepared>,
    scope: &mut TransactionScope<'_>,
) -> Result<ConversationReceipt, ApplyError> {
    if mutation.agent.conversation.turn_timeout.is_some() {
        crate::store::turn_timeouts::floor::retain(store, scope.session())
            .await
            .map_err(ApplyError::Driver)?;
    }
    let row = scope
        .find_one(&store.agents, doc! {"_id":mutation.agent.id.as_str()})
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let current = read_agent(&row).map_err(ApplyError::Domain)?;
    if !matches!(source, PublicationSource::Checkpoint) && current.status == AgentStatus::Restarting
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    if !matches!(source, PublicationSource::TurnPolicy) {
        layer2_core::sandbox::turn_timeout::validate_ordinary_publication(&current, mutation)
            .map_err(ApplyError::Domain)?;
    }
    // Only stale-turn and timeout publication install their checkpoint in
    // this transaction step. Every supplied checkpoint owns its log batch.
    let exact_checkpoint = if matches!(
        source,
        PublicationSource::StaleTurn | PublicationSource::TurnPolicy
    ) {
        Some(checkpoint.ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?)
    } else {
        None
    };
    if read_format(&row).map_err(ApplyError::Domain)?.is_none() && adoption.is_none() {
        let caller = match source {
            PublicationSource::Conversation => ScanCaller::ConversationPublication,
            PublicationSource::Checkpoint
            | PublicationSource::StaleTurn
            | PublicationSource::TurnPolicy => ScanCaller::Checkpoint,
        };
        return Box::pin(domain::publication::apply_mutation_with_capacity(
            caller,
            store,
            mutation,
            scope.session(),
            capacity,
            exact_checkpoint,
            checkpoint.is_none(),
        ))
        .await;
    }
    Box::pin(apply_segmented(
        store,
        mutation,
        capacity,
        checkpoint,
        adoption,
        scope,
        (row, exact_checkpoint),
    ))
    .await
}

// Keep the two format implementations in separate futures. A legacy call must
// not reserve the segmented planner's temporary stack frames while it polls.
async fn apply_segmented(
    store: &MongoSandboxStore,
    mutation: &AgentConversationMutation,
    capacity: Option<&AgentConversationCapacitySettlement>,
    checkpoint: Option<&AgentMessageCheckpoint>,
    adoption: Option<&adoption::Prepared>,
    scope: &mut TransactionScope<'_>,
    source: (mongodb::bson::Document, Option<&AgentMessageCheckpoint>),
) -> Result<ConversationReceipt, ApplyError> {
    let (row, exact_checkpoint) = source;
    let current = read_agent(&row).map_err(ApplyError::Domain)?;
    let captured = Box::pin(capture::capture_transaction(store, &current, scope)).await?;
    domain::publication::before(store, &current, mutation, scope.session()).await?;
    if let Some(proof) = capacity {
        proof
            .validate_snapshot(
                &current,
                domain::checkpoint::read(&row)
                    .map_err(ApplyError::Domain)?
                    .as_ref(),
            )
            .map_err(ApplyError::Domain)?;
        // A closed rollover gate is uncertainty, never deterministic capacity.
        // Only a batch that cannot fit a fresh normal segment permits settlement.
        match writer_plan::needs_normal_rollover(captured.active_head(), proof.refused()) {
            Err(SandboxStoreError::AgentLogCapacityExceeded) => {}
            Ok(_) => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
            Err(error) => return Err(ApplyError::Domain(error)),
        }
    } else {
        domain::validate_mutation(&current, captured.through(), mutation)
            .map_err(ApplyError::Domain)?;
    }
    domain::publication::require_cleanup(&row, &current, mutation)?;
    let prepared = prepare_mutation(&row, &current, mutation, checkpoint)?;
    let effective = prepared.effective();
    let command_dispatch = Box::pin(domain::publication::bind_domain(
        store,
        &current,
        captured.projection().latest_turn,
        effective,
        capacity.is_some(),
        scope.session(),
    ))
    .await?;
    let operation = identity(effective, capacity.is_some(), checkpoint)?;
    let mut fields = agent_replacement_fields(&effective.agent).map_err(ApplyError::Domain)?;
    crate::store::cancel_output_revisions::record(
        &row,
        &current,
        &effective.agent,
        &effective.agent_logs,
        &mut fields,
    );
    if let Some(value) = exact_checkpoint {
        domain::checkpoint::set_field(&mut fields, value).map_err(ApplyError::Domain)?;
    } else {
        domain::carry_checkpoint_fields(&row, &current, &effective.agent, &mut fields)
            .map_err(ApplyError::Domain)?;
    }
    let recorded = Box::pin(writer_commit::publish_prepared(
        store,
        scope,
        &captured,
        PublicationInput {
            operation: &operation,
            current: &current,
            next: &effective.agent,
            logs: &prepared.logs,
            capacity: if capacity.is_some() || prepared.spliced() {
                AppendCapacity::StopOrFailure
            } else {
                AppendCapacity::Normal
            },
            result_digest: result_digest(effective, checkpoint)?,
        },
        AggregateUpdate {
            filter: doc! {"_id":current.id.as_str()},
            fields,
        },
        adoption.map(|value| (&value.bootstrap, &value.admission)),
    ))
    .await?;
    crate::store::suggestions::enqueue(store, &effective.agent, &prepared.logs, scope.session())
        .await?;
    Ok(ConversationReceipt {
        segmented: Some(recorded),
        command_dispatch,
        agent: effective.agent.clone(),
        logs: prepared.logs,
    })
}

pub(super) struct PreparedMutation<'a> {
    original: &'a AgentConversationMutation,
    derived: Option<AgentConversationMutation>,
    pub(super) logs: Vec<AgentLogEntry>,
}

impl<'a> PreparedMutation<'a> {
    pub(super) fn effective(&self) -> &AgentConversationMutation {
        self.derived.as_ref().unwrap_or(self.original)
    }

    pub(super) fn spliced(&self) -> bool {
        self.derived.is_some()
    }
}

pub(super) fn prepare_mutation<'a>(
    row: &mongodb::bson::Document,
    current: &Agent,
    mutation: &'a AgentConversationMutation,
    checkpoint: Option<&AgentMessageCheckpoint>,
) -> Result<PreparedMutation<'a>, ApplyError> {
    let mut logs = domain::conversation_logs(mutation).map_err(ApplyError::Domain)?;
    let mut derived = None;
    if checkpoint.is_none() {
        let mut next = mutation.agent.clone();
        let count = logs.len();
        domain::checkpoint::finish_published_text(row, current, &mut next, &mut logs)
            .map_err(ApplyError::Domain)?;
        if logs.len() > count {
            let mut output = mutation.clone();
            output.agent = next;
            output.agent_logs = logs.iter().map(|entry| entry.kind.clone()).collect();
            derived = Some(output);
        }
    }
    Ok(PreparedMutation {
        original: mutation,
        derived,
        logs,
    })
}

fn identity(
    mutation: &AgentConversationMutation,
    capacity: bool,
    checkpoint: Option<&AgentMessageCheckpoint>,
) -> Result<publication::PublicationIdentity, ApplyError> {
    Ok(publication::PublicationIdentity {
        key: format!(
            "conversation:{}:{}",
            mutation.expected_agent_revision, mutation.expected_last_seq
        ),
        fingerprint: publication::request_digest(&(
            &mutation.agent,
            &mutation.agent_logs,
            &mutation.command_claim,
            mutation.expected_agent_revision,
            mutation.expected_last_seq,
            mutation.runtime_generation,
            &mutation.appended_at,
            capacity,
            checkpoint,
        ))
        .map_err(ApplyError::Domain)?,
        appended_at: mutation.appended_at.clone(),
    })
}

fn result_digest(
    mutation: &AgentConversationMutation,
    checkpoint: Option<&AgentMessageCheckpoint>,
) -> Result<mongodb::bson::Binary, ApplyError> {
    publication::result_digest(&(
        &mutation.agent,
        &mutation.agent_logs,
        &mutation.command_claim,
        checkpoint,
    ))
    .map_err(ApplyError::Domain)
}

pub(super) async fn require_replay(
    store: &MongoSandboxStore,
    mutation: Option<&AgentConversationMutation>,
    checkpoint: &AgentMessageCheckpoint,
    capacity: bool,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let Some(mutation) = mutation else {
        return Ok(());
    };
    let row = scope
        .find_one(&store.agents, doc! {"_id":mutation.agent.id.as_str()})
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    if read_format(&row).map_err(ApplyError::Domain)?.is_none() {
        return Ok(());
    }
    let operation = identity(mutation, capacity, Some(checkpoint))?;
    let logs = domain::conversation_logs(mutation).map_err(ApplyError::Domain)?;
    let digest = result_digest(mutation, Some(checkpoint))?;
    match super::writer_reconcile::reconcile_transaction(
        store,
        &operation,
        &mutation.agent,
        &logs,
        &digest,
        scope.session(),
    )
    .await
    .map_err(ApplyError::Domain)?
    {
        super::writer_reconcile::Outcome::Recorded(_) => Ok(()),
        super::writer_reconcile::Outcome::Unknown => {
            Err(ApplyError::Domain(SandboxStoreError::Unavailable(
                "checkpoint has no exact original segmented publication receipt".into(),
            )))
        }
    }
}

#[cfg(test)]
#[path = "conversation_tests.rs"]
mod tests;
