//! Private assistant assembly and exact update receipt on the Agent document.

use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::transaction_terminal::{box_future, run_admitted};
use cma_am_mongo_primitives::guarded::{
    side_write_with_generation_where, GuardedWriteError, RuntimeGenerationField, TransitionOutcome,
};
use layer2_core::sandbox::store::AgentMessageCheckpoint;
use layer2_core::sandbox::AgentUpdateOutcome;
use mongodb::bson::{Bson, Document};

use super::*;
use crate::store::sandbox_mongo::{commit_checkpoint, record_bson};
use crate::telemetry::agent_output::terminal::{
    commit_confirmed, commit_is_observed, commit_retry, commit_started,
};
use layer3_adapter::terminal_observation::Outcome;
use tokio::time::Instant;

pub(in crate::store) const FIELD: &str = "agent_message_checkpoint";
pub(super) use cma_core_store::conversation_checkpoint_replay::LEASE_FIELD;

#[derive(Clone, Copy)]
pub(in crate::store) enum Publication<'a> {
    Live(&'a AgentMessageCheckpoint),
    Settlement(&'a AgentMessageCheckpoint),
}

impl Publication<'_> {
    pub(in crate::store) fn install(
        self,
        row: &Document,
        fields: &mut Document,
    ) -> Result<(), SandboxStoreError> {
        match self {
            Self::Live(value) => {
                fields.insert(
                    LEASE_FIELD,
                    publication::checkpoint_lease_record(row, &value.update_id),
                );
                set_field(fields, value)
            }
            Self::Settlement(value) => set_field(fields, value),
        }
    }
}

pub(in crate::store) fn set_field(
    fields: &mut Document,
    value: &AgentMessageCheckpoint,
) -> Result<(), SandboxStoreError> {
    value.validate()?;
    let encoded = record_bson(value).map_err(SandboxStoreError::Corrupt)?;
    fields.insert(FIELD, encoded);
    Ok(())
}

pub(in super::super) fn carry_fields(
    row: &Document,
    current: &Agent,
    next: &Agent,
    fields: &mut Document,
) -> Result<(), SandboxStoreError> {
    if let Some(checkpoint) = read(row)?.and_then(|value| value.advance(current, next)) {
        fields.insert(
            FIELD,
            record_bson(&checkpoint).map_err(SandboxStoreError::Corrupt)?,
        );
    }
    Ok(())
}

pub(in crate::store) fn read(
    row: &Document,
) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
    let Some(value) = row.get(FIELD) else {
        return Ok(None);
    };
    let checkpoint: AgentMessageCheckpoint = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|_| SandboxStoreError::Corrupt("invalid agent message checkpoint".into()))?;
    checkpoint.validate()?;
    Ok(Some(checkpoint))
}

/// Only output that carries into the verified successor can pin its attachment.
pub(in crate::store) fn reopened_stream(
    row: &Document,
    current: &Agent,
    next: &Agent,
    target_generation: u64,
) -> Result<Option<String>, SandboxStoreError> {
    Ok(read(row)?
        .and_then(|checkpoint| checkpoint.advance(current, next))
        .filter(|checkpoint| {
            checkpoint.runtime_generation == target_generation && checkpoint.matches(next)
        })
        .and_then(|checkpoint| checkpoint.output)
        .map(|output| output.stream_id))
}

pub(in crate::store) fn finish_published_text(
    row: &Document,
    current: &Agent,
    next: &mut Agent,
    logs: &mut Vec<AgentLogEntry>,
) -> Result<(), SandboxStoreError> {
    cma_core_store::conversation_terminal_text::finish_published_text(
        || read(row),
        current,
        next,
        logs,
    )
}

pub(super) async fn load(
    store: &MongoSandboxStore,
    id: &AgentId,
) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
    Ok(load_snapshot(store, id)
        .await?
        .and_then(|snapshot| snapshot.checkpoint))
}

pub(super) async fn load_snapshot(
    store: &MongoSandboxStore,
    id: &AgentId,
) -> Result<Option<layer2_core::sandbox::store::AgentMessageSnapshot>, SandboxStoreError> {
    store
        .agents
        .find_one(doc! { "_id": id.as_str() })
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .as_ref()
        .map(|row| {
            Ok(layer2_core::sandbox::store::AgentMessageSnapshot {
                agent: read_agent(row)?,
                checkpoint: read(row)?,
            })
        })
        .transpose()
}

pub(super) async fn carry(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    next: &Agent,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    if let Some(checkpoint) = read(row).map_err(ApplyError::Domain)? {
        let carried = checkpoint.advance(current, next);
        write(store, next, carried.as_ref(), session).await?;
    }
    Ok(())
}

pub(in crate::store) enum Authority {
    Live,
    StaleTurn,
    TurnPolicy,
    Reopen(Box<layer2_core::sandbox::store::AgentReopenGuard>),
    Capacity(Box<layer2_core::sandbox::store::AgentConversationCapacitySettlement>),
}

// Allocate the transaction future before the caller starts polling it. Boxing
// inside an async caller still reserves its construction temporary on that stack.
pub(super) fn commit(
    store: &MongoSandboxStore,
    current: Agent,
    previous: Option<AgentMessageCheckpoint>,
    next: AgentMessageCheckpoint,
    mutation: Option<AgentConversationMutation>,
    authority: Authority,
) -> impl std::future::Future<Output = Result<AgentUpdateOutcome, SandboxStoreError>> + '_ {
    Box::pin(commit_inner(
        store, current, previous, next, mutation, authority,
    ))
}

// A refusal before commit cannot have published this checkpoint. Preserve
// ambiguity only once a commit has actually been attempted.
fn before_commit(error: SandboxStoreError) -> SandboxStoreError {
    match error {
        SandboxStoreError::Unavailable(detail) => {
            SandboxStoreError::AgentMessageUpdateUnpublished(detail)
        }
        other => other,
    }
}

async fn commit_inner(
    store: &MongoSandboxStore,
    current: Agent,
    previous: Option<AgentMessageCheckpoint>,
    next: AgentMessageCheckpoint,
    mutation: Option<AgentConversationMutation>,
    authority: Authority,
) -> Result<AgentUpdateOutcome, SandboxStoreError> {
    next.validate()?;
    let owner = layer2_core::agent_ownership::execution_owner();
    if let Some(mutation) = &mutation {
        ensure_append_batch_size(mutation.agent_logs.len())?;
    }
    let acquire = || async {
        let writer = store.agent_writes.lock(&current.id).await;
        let platform = match &mutation {
            Some(mutation) => store.conversation_platform_guard(mutation).await,
            None => None,
        };
        (writer, platform)
    };
    let mut preflight = Some(acquire().await);
    let adoption = match (&authority, mutation.as_ref()) {
        (Authority::Live, Some(mutation)) => {
            Box::pin(scoped::adoption::prepare(store, mutation, Some(&next)))
                .await
                .map_err(before_commit)?
        }
        _ => None,
    };
    let member = owner
        .as_ref()
        .map(|owner| owner.instance_id.clone())
        .or_else(|| store.admitted_owner_member(&current.id));
    let mut last_transient = None;
    commit_started();
    for attempt in 0..TRANSACTION_ATTEMPTS {
        contention::backoff(attempt).await;
        // Yield to queued controls between confirmed aborts. Every attempt
        // revalidates the same publication in a fresh transaction.
        let _guards = match preflight.take() {
            Some(guards) => guards,
            None => acquire().await,
        };
        let (mut session, admission) = match store
            .open_admitted_session(member.as_deref(), store_deadline(), "agent_checkpoint")
            .await
        {
            Ok(opened) => opened,
            Err(AdmittedOpenError::Timeout) => {
                return Err(SandboxStoreError::AgentMessageUpdateUnpublished(
                    "member write admission deadline exceeded".into(),
                ))
            }
            Err(AdmittedOpenError::Driver(error)) if is_transient(&error) => {
                commit_retry(Outcome::Unavailable);
                last_transient = Some(error.to_string());
                continue;
            }
            Err(AdmittedOpenError::Driver(error)) => {
                return Err(SandboxStoreError::AgentMessageUpdateUnpublished(
                    error.to_string(),
                ));
            }
        };
        let previous_revision = mutation
            .as_ref()
            .map(|mutation| mutation.expected_agent_revision);
        let step = run_admitted(admission, || async {
            let mut scope = match TransactionScope::start(&mut session).await {
                Ok(scope) => scope,
                Err(error) if is_transient(&error) => {
                    commit_retry(Outcome::Unavailable);
                    last_transient = Some(error.to_string());
                    return Ok(None);
                }
                Err(error) => {
                    return Err(SandboxStoreError::AgentMessageUpdateUnpublished(
                        error.to_string(),
                    ))
                }
            };
            let applied = box_future(|| async {
                let result = scoped::checkpoint::apply(
                    store,
                    (&current, adoption.as_ref()),
                    previous.as_ref(),
                    &next,
                    mutation.as_ref(),
                    &authority,
                    &mut scope,
                )
                .await?;
                // A fresh publication fences this owner in publication::before.
                // Replays (even with a mutation) and quiet checkpoints do not.
                if result.1.is_none() {
                    scoped::fence_checkpoint_writer(store, &current.id, owner.as_ref(), &mut scope)
                        .await?;
                }
                Ok(result)
            })
            .await;
            scope.release();
            let (outcome, publication) = match applied {
                Ok(outcome) => outcome,
                Err(ApplyError::Domain(error)) => {
                    if matches!(error, SandboxStoreError::Conflict) {
                        commit_retry(Outcome::Conflict);
                    }
                    let _ = session.abort_guarded().await;
                    return Err(before_commit(error));
                }
                Err(ApplyError::Driver(error)) if is_transient(&error) => {
                    commit_retry(Outcome::Conflict);
                    let _ = session.abort_guarded().await;
                    last_transient = Some(error.to_string());
                    return Ok(None);
                }
                Err(ApplyError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(SandboxStoreError::AgentMessageUpdateUnpublished(
                        error.to_string(),
                    ));
                }
            };
            if let Some(mutation) = &mutation {
                admission::require_current(mutation, &mut session)
                    .await
                    .map_err(before_commit)?;
            }
            match commit_checkpoint(&mut session).await {
                CommitOutcome::Committed => Ok(Some(Ok((outcome, publication)))),
                CommitOutcome::Retry(error) => {
                    commit_retry(Outcome::Conflict);
                    last_transient = Some(error.to_string());
                    Ok(None)
                }
                CommitOutcome::Unknown(error) => {
                    Ok(Some(Err((publication, session.operation_time(), error))))
                }
                CommitOutcome::Failed(error) => {
                    Err(SandboxStoreError::Unavailable(error.to_string()))
                }
            }
        })
        .await?;
        match step {
            None => continue,
            Some(Ok((outcome, publication))) => {
                commit_confirmed((outcome.turn_closed && commit_is_observed()).then(Instant::now));
                if let Some(receipt) = &publication {
                    if let Some(previous_revision) = previous_revision {
                        crate::telemetry::work::admission_writer_committed(
                            &receipt.agent,
                            previous_revision,
                            &receipt.logs,
                            "message_checkpoint",
                            "committed",
                        );
                    }
                    publish_work(store, &outcome.appended, "committed");
                }
                return Ok(outcome);
            }
            Some(Err((publication, op_time, error))) => {
                let snapshot_time = op_time.ok_or_else(|| {
                    SandboxStoreError::Unavailable(format!(
                        "agent message commit remained unknown without an operation time: {error}"
                    ))
                })?;
                let commit_error = error.to_string();
                let unresolved = commit_error.clone();
                let store = store.clone();
                let capacity = match &authority {
                    Authority::Capacity(proof) => Some(proof.clone()),
                    _ => None,
                };
                let observed = commit_is_observed();
                let expected =
                    (matches!(authority, Authority::Live) || capacity.is_some()).then(|| {
                        mutation
                            .as_ref()
                            .map_or(&current, |mutation| &mutation.agent)
                            .clone()
                    });
                let reanchor = mutation.is_none()
                    && previous
                        .as_ref()
                        .and_then(|value| value.reanchored(&current))
                        .as_ref()
                        == Some(&next);
                let (confirmed, confirmed_at) =
                    wait_for_reconciliation("agent message commit", async move {
                        let confirmed = Box::pin(publication::reconcile_checkpoint(
                            &store,
                            (&current.id, expected.as_ref(), owner.as_ref()),
                            &next,
                            snapshot_time,
                            reanchor,
                            capacity.as_deref(),
                            publication.as_ref(),
                        ))
                        .await?
                        .ok_or_else(|| {
                            SandboxStoreError::Unavailable(format!(
                                "agent message commit remained unknown: {unresolved}"
                            ))
                        })?;
                        let confirmed_at = (observed && confirmed.turn_closed).then(Instant::now);
                        if let Some(receipt) = &publication {
                            if let Some(previous_revision) = previous_revision {
                                crate::telemetry::work::admission_writer_committed(
                                    &receipt.agent,
                                    previous_revision,
                                    &receipt.logs,
                                    "message_checkpoint",
                                    "reconciled",
                                );
                            }
                            publish_work(&store, &confirmed.appended, "reconciled");
                        }
                        Ok::<_, SandboxStoreError>((confirmed, confirmed_at))
                    })
                    .await
                    .map_err(|deadline| {
                        SandboxStoreError::Unavailable(format!(
                            "{deadline}; ambiguous commit: {commit_error}"
                        ))
                    })??;
                commit_confirmed(confirmed_at);
                return Ok(confirmed);
            }
        }
    }
    // Every attempt here failed before commit or was definitively aborted.
    // Let the recorder refresh its snapshot; Unavailable would retain an
    // ambiguous receipt that can never follow a later checkpoint advance.
    // Unknown commit outcomes return through reconciliation above instead.
    Err(contention::exhausted(last_transient))
}

pub(in crate::store) use super::publication::{replay, replay_at_anchor};

pub(in crate::store) async fn write(
    store: &MongoSandboxStore,
    current: &Agent,
    checkpoint: Option<&AgentMessageCheckpoint>,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let row = store
        .agents
        .find_one(doc! {"_id":current.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    write_from_row(store, current, &row, checkpoint, session).await
}

/// Only use a row read in this transaction whose aggregate has not been mutated.
/// Publication may change the format/head as well as revision and last_seq.
pub(in crate::store) async fn write_from_row(
    store: &MongoSandboxStore,
    current: &Agent,
    row: &Document,
    checkpoint: Option<&AgentMessageCheckpoint>,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let update = match checkpoint {
        Some(checkpoint) => {
            let mut fields = Document::new();
            Publication::Live(checkpoint)
                .install(row, &mut fields)
                .map_err(ApplyError::Domain)?;
            doc! { "$set": fields }
        }
        None => doc! { "$unset": { FIELD: "", LEASE_FIELD: "" } },
    };
    write_metadata(store, current, row, update, session).await
}

pub(in crate::store) async fn write_metadata(
    store: &MongoSandboxStore,
    current: &Agent,
    row: &Document,
    update: Document,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    super::super::agent_log_segments::ordinary::source(store, current, row, session).await?;
    let mut filter = super::super::agent_capacity_recovery::source::envelope_filter(current, row)
        .map_err(ApplyError::Domain)?;
    filter.insert(
        "record.conversation.last_seq",
        signed(current.conversation.last_seq, "checkpoint sequence")
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
    );
    filter.insert("channel_history_seal", doc! {"$exists":false});
    if let Some(generation) = current.conversation.runtime_generation {
        let result = side_write_with_generation_where(
            &store.agents,
            session,
            current.id.as_str(),
            RuntimeGenerationField::AgentConversation,
            generation,
            filter,
            update,
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => classify_write(error),
            GuardedWriteError::Invalid(detail) => {
                ApplyError::Domain(SandboxStoreError::Corrupt(detail))
            }
        })?;
        return match result {
            TransitionOutcome::Applied => Ok(()),
            _ => Err(ApplyError::Domain(SandboxStoreError::Conflict)),
        };
    }
    // A retained checkpoint can be cleared while the conversation is detached.
    if update.contains_key("$unset") {
        filter.insert("record.conversation.runtime_generation", Bson::Null);
        let result = store
            .agents
            .update_one(filter, update)
            .session(session)
            .await
            .map_err(classify_write)?;
        if result.matched_count == 1 {
            return Ok(());
        }
    }
    Err(ApplyError::Domain(SandboxStoreError::Conflict))
}
