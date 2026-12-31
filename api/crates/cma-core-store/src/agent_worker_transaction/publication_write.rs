//! Write the final Agent and the log of one worker publication under its work lease.
use cma_kit_mongo::signed;
use layer2_core::sandbox::{
    store::{AgentWorkMutation, SandboxStoreError},
    Agent, AgentLogCheckpoint, AgentLogEntry, AgentWorkLease,
};
use mongodb::{
    bson::{doc, Binary, Document},
    ClientSession,
};

use super::{
    contention::diagnose_phase,
    pending_adoption::{prepared::Prepared, selection::AdoptionStore},
    publication_history::History,
    publication_log::final_agent_and_logs,
    publication_step::publishes_without_effect,
};
use crate::{
    agent_admission_errors::ApplyError,
    agent_log_segments::{
        publication::{request_digest, result_digest, PublicationIdentity},
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::{
            publish_existing, publish_prepared, AggregateUpdate, PublicationInput,
            PublicationStore, Recorded,
        },
        writer_plan::capacity::AppendCapacity,
        TransactionLogError,
    },
    agent_log_storage::{
        legacy_append::{audit_checkpoint, prepare_append, PreparedAppend},
        legacy_proof::LegacyProofStore,
        summary::LogSummary,
        INTEGRITY_FIELD,
    },
    agent_restart_dispatch::live_restart_expression,
    agent_worker_capacity::{publication_capacity, stop_can_use_delete_reserve},
    conversation_checkpoint_storage::{carry_fields, finish_published_text},
    lifecycle_transaction::integrity_write::classify_aggregate_write,
    sandbox_storage::agent_records::agent_replacement_fields,
    worktrees::rules::cas_matched_one,
    CoreStore, DOCUMENT_SCHEMA_VERSION,
};

pub mod rules;
use rules::{
    interrupted_turn, live_lease, published_log, uses_delete_reserve, LiveLease, PublishedLog,
};

const CONFLICT: ApplyError = ApplyError::Domain(SandboxStoreError::Conflict);

/// The Agent that a transaction read, with its row and the publication for it.
#[derive(Clone, Copy)]
pub struct PublishedAgent<'a> {
    pub row: &'a Document,
    pub current: &'a Agent,
    pub mutation: &'a AgentWorkMutation,
}

/// The final Agent and the log of one publication with the identity of its request.
pub struct WorkerPublication {
    pub operation: PublicationIdentity,
    pub next: Agent,
    pub logs: Vec<AgentLogEntry>,
    pub capacity: AppendCapacity,
    pub result_digest: Binary,
}

impl WorkerPublication {
    // formal: no decision — Borrow every part of this publication beside the current Agent.
    fn input<'a>(&'a self, current: &'a Agent) -> PublicationInput<'a> {
        PublicationInput {
            operation: &self.operation,
            current,
            next: &self.next,
            logs: &self.logs,
            capacity: self.capacity,
            result_digest: self.result_digest.clone(),
        }
    }
}

/// A staged log with the store that captures its source.
pub type StagedLog<'a, 'store, S> = (&'a AdoptionStore<'store, S>, &'a Prepared);

// formal: core — Name a publication that interrupts the turn of its Agent. | Layer 2 log entry | View the first entry as the capacity evidence that names it. | agent_worker_transaction::publication_write::rules::interrupted_turn
pub fn interrupts_turn(mutation: &AgentWorkMutation) -> bool {
    interrupted_turn(mutation.agent_logs.first().map(Into::into))
}

/// Number the entries of a publication and complete the text of the turn that it ends.
// formal: core — Number the original entries after the current head, then add the published text of a closed turn. | Layer 2 Agent and BSON | The checkpoint of the row names its own rule. | agent_worker_transaction::publication_log::rules::log_position
pub fn final_work(source: PublishedAgent<'_>) -> Result<(Agent, Vec<AgentLogEntry>), ApplyError> {
    let PublishedAgent {
        row,
        current,
        mutation,
    } = source;
    let (mut next, mut logs) = final_agent_and_logs(current, mutation)?;
    finish_published_text(row, current, &mut next, &mut logs)?;
    Ok((next, logs))
}

/// Bind the original submitted publication, never a freshly read head or lease.
#[doc(hidden)]
// formal: blocked — Digest the eight submitted parts of a publication and name it by the expected revision. | Serde, SHA-256 and std::fmt | Every part has its own place in the digest. | publication_write::an_ordinary_publication_names_its_request
pub fn ordinary_identity(mutation: &AgentWorkMutation) -> Result<PublicationIdentity, ApplyError> {
    let fingerprint = request_digest(&(
        &mutation.agent,
        &mutation.agent_logs,
        &mutation.sandbox_event,
        mutation.worktree.as_ref().map(|next| &next.worktree),
        mutation.expected_agent_revision,
        &mutation.holder,
        mutation.fence,
        &mutation.appended_at,
    ))?;
    Ok(PublicationIdentity {
        key: format!("worker:{}", mutation.expected_agent_revision),
        fingerprint,
        appended_at: mutation.appended_at.clone(),
    })
}

// formal: core — Require the lease under which the server compares the time of this write. | BSON document and the server clock | Only the expression of the named lease enters the filter. | agent_worker_transaction::publication_write::rules::live_lease
fn fence_live_lease(filter: &mut Document, current: &Agent, mutation: &AgentWorkMutation) {
    let effect_free = publishes_without_effect(current, mutation);
    let lease = match live_lease(interrupts_turn(mutation), current.status, effect_free) {
        None => return,
        Some(LiveLease::Restart) => live_restart_expression(),
        Some(LiveLease::Work) => doc! {
            "$gt": [
                {"$dateFromString": {
                    "dateString": "$work_lease_expires_at", "onError": null, "onNull": null,
                }},
                "$$NOW",
            ],
        },
    };
    filter.insert("$expr", lease);
}

/// Select the Agent at the expected revision, under exactly the work lease that was read.
#[doc(hidden)]
// formal: core — Name the read Agent, its lease and the lease that must still be live. | BSON document | A number that cannot be stored is a conflict. | agent_worker_transaction::publication_write::rules::live_lease
pub fn agent_filter(
    (current, lease): (&Agent, &AgentWorkLease),
    mutation: &AgentWorkMutation,
) -> Result<Document, ApplyError> {
    let stored = |number, name| signed(number, name).map_err(|_| CONFLICT);
    let mut filter = doc! {
        "_id": current.id.as_str(),
        "revision": stored(mutation.expected_agent_revision, "worker revision")?,
        "work_lease_holder": &mutation.holder,
        "work_lease_fence": stored(mutation.fence, "worker fence")?,
        "work_lease_expires_at": &lease.expires_at,
        "work_next_fence": stored(current.work.next_fence, "next fence")?,
    };
    fence_live_lease(&mut filter, current, mutation);
    Ok(filter)
}

// formal: no decision — Encode the next Agent and carry the message checkpoint of its row.
fn agent_fields(row: &Document, current: &Agent, next: &Agent) -> Result<Document, ApplyError> {
    let mut fields = agent_replacement_fields(next)?;
    carry_fields(row, current, next, &mut fields)?;
    Ok(fields)
}

/// Prepare one publication on an Agent with segments. `staged` is the operation of a staged log.
#[doc(hidden)]
// formal: core — Require the work lease that was read, and allow the reserve of the publication's own evidence. | Serde, SHA-256 and BSON | A staged log keeps its original operation; another publication names its own request. Also decided by agent_worker_transaction::publication_write::rules::live_lease. | agent_worker_capacity::rules::publication_reserve
pub fn worker_publication(
    source: PublishedAgent<'_>,
    staged: Option<PublicationIdentity>,
) -> Result<(WorkerPublication, AggregateUpdate), ApplyError> {
    let PublishedAgent {
        row,
        current,
        mutation,
    } = source;
    let (next, logs) = final_work(source)?;
    let operation = staged.map_or_else(|| ordinary_identity(mutation), Ok)?;
    let lease = current.work.lease.as_ref().ok_or(CONFLICT)?;
    let fields = agent_fields(row, current, &next)?;
    let filter = agent_filter((current, lease), mutation)?;
    let publication = WorkerPublication {
        operation,
        capacity: publication_capacity(current, mutation),
        result_digest: result_digest(&next)?,
        next,
        logs,
    };
    Ok((publication, AggregateUpdate { filter, fields }))
}

/// Publish on an Agent with segments, or adopt its staged segments. Nothing is recorded for an Agent without them.
// formal: core — Adopt a staged log, else publish on the stored segments, else leave the log to the caller. | MongoDB driver | A driver error reports the phase that it ended. | agent_worker_transaction::publication_write::rules::published_log
pub async fn publish_log<S: PublicationStore<Identity = TransactionIdentity>>(
    store: &S,
    staged: Option<StagedLog<'_, '_, S>>,
    source: PublishedAgent<'_>,
    segmented: bool,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<Recorded>, ApplyError> {
    let (phase, recorded) = match published_log(staged, segmented) {
        PublishedLog::Legacy => return Ok(None),
        PublishedLog::Segmented => {
            let recorded = publish_segments(store, source, scope).await;
            ("segmented_publication", recorded)
        }
        PublishedLog::Adopted(staged) => {
            let recorded = adopt_segments(staged, source, scope).await;
            ("segmented_adoption", recorded)
        }
    };
    if let Err(ApplyError::Driver(error)) = &recorded {
        diagnose_phase(source.mutation, phase, error);
    }
    recorded.map(Some)
}

// formal: no decision — Publish the prepared Agent and log on the stored segments.
async fn publish_segments<S: PublicationStore<Identity = TransactionIdentity>>(
    store: &S,
    source: PublishedAgent<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<Recorded, ApplyError> {
    let (publication, aggregate) = worker_publication(source, None)?;
    let input = publication.input(source.current);
    Ok(publish_existing(store, scope, input, aggregate).await?)
}

// formal: no decision — Capture the staged source in this transaction, hold its witness and publish on its segments.
async fn adopt_segments<S: PublicationStore<Identity = TransactionIdentity>>(
    (store, staged): StagedLog<'_, '_, S>,
    source: PublishedAgent<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<Recorded, ApplyError> {
    let PublishedAgent {
        row,
        current,
        mutation,
    } = source;
    let (publication, mut aggregate) = worker_publication(source, Some(staged.operation()))?;
    let captured = staged.capture(store, row, current, mutation, scope).await?;
    staged.fence_fields(&mut aggregate.filter, &mut aggregate.fields)?;
    let input = publication.input(current);
    let adoption = Some((&staged.bootstrap, &staged.admission));
    Ok(publish_prepared(store.log, scope, &captured, input, aggregate, adoption).await?)
}

/// Continue the checkpoint of a proved log, or audit the complete one.
// formal: core — Keep a stored checkpoint, and audit every entry of a log without one. | MongoDB driver, BSON and Layer 2 checkpoints | The audit names its own rule. | agent_log_storage::semantic_audit::rules::audit_step
pub(super) async fn prior_checkpoint<S: LegacyProofStore>(
    store: &S,
    current: &Agent,
    (summary, entries): (&LogSummary, &[AgentLogEntry]),
    session: &mut ClientSession,
) -> Result<AgentLogCheckpoint, TransactionLogError> {
    match summary.semantic() {
        Some(checkpoint) => Ok(checkpoint.clone()),
        None => audit_checkpoint(store, current, entries, session).await,
    }
}

/// Append the log of one publication behind its proved history, and write the Agent with the new proof.
// formal: core — Give a Stop on a full log the reserve of a Delete when its evidence allows it. | MongoDB driver and BSON | The checkpoint is audited before the append is prepared, and the Agent is written before its rows. Also decided by agent_worker_capacity::rules::publication_reserve and agent_worker_capacity::rules::stop_may_use_delete. | agent_worker_transaction::publication_write::rules::uses_delete_reserve
pub async fn append_history<S: LegacyProofStore>(
    (store, core): (&S, &CoreStore),
    source: PublishedAgent<'_>,
    (next, logs): (&Agent, &[AgentLogEntry]),
    history: &History,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let PublishedAgent {
        current, mutation, ..
    } = source;
    let summary = &history.summary;
    let proved = (summary, history.entries.as_slice());
    let prior = prior_checkpoint(store, current, proved, session).await?;
    history.audited();
    let checkpoint = prior.after_append(logs, next)?;
    let prepare = |space| {
        let checkpoint = checkpoint.clone();
        prepare_append(current, summary, logs, next.revision, checkpoint, space)
    };
    let mut prepared = prepare(publication_capacity(current, mutation));
    let full = matches!(prepared, Err(SandboxStoreError::AgentLogCapacityExceeded));
    if uses_delete_reserve(full, stop_can_use_delete_reserve(current, mutation)) {
        prepared = prepare(AppendCapacity::Delete);
    }
    let PreparedAppend {
        integrity,
        documents,
    } = prepared?;
    advance_agent(core, source, next, integrity, session).await?;
    core.insert_log_batch(&documents, session).await?;
    Ok(())
}

/// Write the next Agent over exactly the one that the transaction read, under its work lease.
// formal: core — Replace one unchanged Agent under the lease that was read, and report every other result as a conflict. | MongoDB driver and BSON | A sealed or cleaned Agent is not written. Also decided by lifecycle_transaction::publication_rules::publication_write_failure and agent_worker_transaction::publication_write::rules::live_lease. | worktrees::rules::cas_matched_one
pub async fn advance_agent(
    store: &CoreStore,
    source: PublishedAgent<'_>,
    next: &Agent,
    integrity: Document,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let PublishedAgent {
        row,
        current,
        mutation,
    } = source;
    let lease = current.work.lease.as_ref().ok_or(CONFLICT)?;
    let position = |agent: &Agent| {
        signed(agent.conversation.last_seq, "agent log sequence")
            .map_err(SandboxStoreError::Corrupt)
    };
    let mut fields = agent_fields(row, current, next)?;
    fields.insert(INTEGRITY_FIELD, integrity);
    fields.insert("last_seq", position(next)?);
    let mut filter = agent_filter((current, lease), mutation)?;
    filter.extend(doc! {
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "last_seq": position(current)?,
        "channel_reuse_cleanup_execution": {"$exists": false},
        "channel_history_seal": {"$exists": false},
    });
    let advanced = store
        .agents()
        .update_one(filter, doc! {"$set": fields})
        .session(session)
        .await
        .map_err(classify_aggregate_write)?;
    if cas_matched_one(advanced.matched_count) {
        Ok(())
    } else {
        Err(CONFLICT)
    }
}
