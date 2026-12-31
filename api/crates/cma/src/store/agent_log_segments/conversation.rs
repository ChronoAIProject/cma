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
use mongodb::bson::{doc, Document};

pub(in crate::store) mod adoption;
pub(in crate::store) mod checkpoint;
mod retirement;
pub(in crate::store) use retirement::{plan_retirement, RetirementPublication};

pub(in crate::store) enum PublicationSource<'a> {
    Conversation,
    Checkpoint,
    Live(&'a mut Document),
    StaleTurn,
    TurnPolicy,
}

pub(in crate::store) async fn fence_checkpoint_writer(
    store: &MongoSandboxStore,
    id: &layer2_core::AgentId,
    owner: Option<&layer2_core::agent_ownership::OwnershipToken>,
    scope: &mut TransactionScope<'_>,
) -> Result<(), crate::store::agent_ownership::FenceError> {
    let Some(ownership) = &store.agent_ownership else {
        return Ok(());
    };
    let owner = owner.filter(|owner| &owner.agent_id == id).ok_or(
        crate::store::agent_ownership::FenceError::Domain(SandboxStoreError::Conflict),
    )?;
    ownership
        .fence_transaction_typed(owner, scope.session())
        .await
}

pub(in crate::store) async fn read_and_fence_checkpoint(
    store: &MongoSandboxStore,
    id: &layer2_core::AgentId,
    authority: Option<domain::publication::ReplayAuthority<'_>>,
    next: &AgentMessageCheckpoint,
    scope: &mut TransactionScope<'_>,
) -> Result<(Document, Agent, Option<AgentMessageCheckpoint>), ApplyError> {
    let row = scope
        .find_one(&store.agents, doc! {"_id": id.as_str()})
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let checkpoint = domain::checkpoint::read(&row).map_err(ApplyError::Domain)?;
    let actual = read_agent(&row).map_err(ApplyError::Domain)?;
    if let (Some(authority), Some(saved)) = (
        authority,
        checkpoint
            .as_ref()
            .filter(|receipt| receipt.update_id == next.update_id),
    ) {
        domain::publication::require_checkpoint_replay(authority, &actual, &row, saved, next)
            .map_err(ApplyError::Domain)?;
        // A write to this Agent serializes a replay acknowledgement with preemption.
        domain::checkpoint::write_metadata(
            store,
            &actual,
            &row,
            doc! {"$inc": {"agent_message_replay_fence": 1_i64}},
            scope.session(),
        )
        .await?;
    }
    Ok((row, actual, checkpoint))
}

pub(in crate::store) async fn apply(
    mut source: PublicationSource<'_>,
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
    let row = match &mut source {
        // Read and validated by the live recorder in this same transaction.
        PublicationSource::Live(row) => std::mem::take(*row),
        _ => scope
            .find_one(&store.agents, doc! {"_id":mutation.agent.id.as_str()})
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?,
    };
    let current = read_agent(&row).map_err(ApplyError::Domain)?;
    let sequenced = if matches!(source, PublicationSource::Conversation) {
        crate::store::cancel_output_revisions::sequence_interrupt(&row, &current, mutation)
    } else {
        None
    };
    let mutation = sequenced.as_deref().unwrap_or(mutation);
    if !matches!(source, PublicationSource::Checkpoint) && current.status == AgentStatus::Restarting
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    if !matches!(source, PublicationSource::TurnPolicy) {
        layer2_core::sandbox::turn_timeout::validate_ordinary_publication(&current, mutation)
            .map_err(ApplyError::Domain)?;
    }
    let required = || checkpoint.ok_or(ApplyError::Domain(SandboxStoreError::Conflict));
    let exact_checkpoint = match source {
        PublicationSource::Live(_) => Some(domain::checkpoint::Publication::Live(required()?)),
        PublicationSource::StaleTurn | PublicationSource::TurnPolicy => {
            Some(domain::checkpoint::Publication::Settlement(required()?))
        }
        _ => None,
    };
    let before = store.notice_publication.as_ref().map(|_| {
        cma_core_store::notice_publication::AgentNoticeBefore {
            id: current.id.clone(),
            owner: current.owner.clone(),
            status: current.status,
        }
    });
    let receipt = if read_format(&row).map_err(ApplyError::Domain)?.is_none() && adoption.is_none() {
        let caller = match source {
            PublicationSource::Conversation => ScanCaller::ConversationPublication,
            PublicationSource::Checkpoint
            | PublicationSource::Live(_)
            | PublicationSource::StaleTurn
            | PublicationSource::TurnPolicy => ScanCaller::Checkpoint,
        };
        Box::pin(domain::publication::apply_mutation_with_capacity(
            caller,
            store,
            (current, row),
            mutation,
            scope.session(),
            capacity,
            exact_checkpoint,
            checkpoint.is_none(),
        ))
        .await?
    } else {
        Box::pin(apply_segmented(
            store,
            mutation,
            capacity,
            checkpoint,
            adoption,
            scope,
            (row, current, exact_checkpoint),
        ))
        .await?
    };
    if let (Some(sink), Some(before)) = (&store.notice_publication, before) {
        sink.stage(
            scope.session(),
            cma_core_store::notice_publication::NoticePublication::AgentLogs {
                before,
                after: &receipt.agent,
                new_entries: &receipt.logs,
            },
        )
        .await
        .map_err(ApplyError::Driver)?;
    }
    Ok(receipt)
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
    source: (Document, Agent, Option<domain::checkpoint::Publication<'_>>),
) -> Result<ConversationReceipt, ApplyError> {
    let (row, current, exact_checkpoint) = source;
    let captured = Box::pin(capture::capture_transaction_row(
        store,
        &current,
        &row,
        scope,
        ScanCaller::Other,
    ))
    .await?;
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
        match writer_plan::needs_normal_rollover(
            captured.active_head(),
            proof.refused(),
            current.conversation.active_turn,
        ) {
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
    crate::store::retained_choice_warning::record_confirmation(
        &effective.agent_logs,
        &row,
        &effective.agent,
        &mut fields,
    );
    crate::store::cancel_output_revisions::record(
        &row,
        &current,
        &effective.agent,
        &effective.agent_logs,
        &mut fields,
    );
    if let Some(value) = exact_checkpoint {
        value
            .install(&row, &mut fields)
            .map_err(ApplyError::Domain)?;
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
