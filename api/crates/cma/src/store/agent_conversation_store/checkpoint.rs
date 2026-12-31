//! Application transaction and Core Store forwarding for Agent checkpoints.

use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::transaction_terminal::{box_future, run_admitted};
use cma_am_mongo_primitives::guarded::{
    side_write_with_generation_where, GuardedWriteError, RuntimeGenerationField, TransitionOutcome,
};
use cma_core_store::conversation_checkpoint_storage::{CheckpointWriteError, CheckpointWritePort};
use layer2_core::sandbox::store::AgentMessageCheckpoint;
use layer2_core::sandbox::AgentUpdateOutcome;
use mongodb::{bson::Document, ClientSession};

use super::*;
use crate::store::sandbox_mongo::commit_checkpoint;
use cma_core_store::agent_output_telemetry::terminal::{
    commit_confirmed, commit_is_observed, commit_retry, commit_started,
};
use layer3_adapter::terminal_observation::Outcome;
use tokio::time::Instant;

#[cfg(test)]
pub(in crate::store) use cma_core_store::conversation_checkpoint_storage::set_field;
pub(in crate::store) use cma_core_store::conversation_checkpoint_storage::{
    carry_fields, finish_published_text, read, reopened_stream, Publication, FIELD, LEASE_FIELD,
};

pub(in crate::store) fn install(
    publication: Publication<'_>,
    row: &Document,
    fields: &mut Document,
) -> Result<(), SandboxStoreError> {
    publication.install(row, fields, publication::checkpoint_lease_record)
}

pub(super) async fn load(
    store: &MongoSandboxStore,
    id: &AgentId,
) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
    store.core().load_message_checkpoint(id, read_agent).await
}

pub(super) async fn load_snapshot(
    store: &MongoSandboxStore,
    id: &AgentId,
) -> Result<Option<layer2_core::sandbox::store::AgentMessageSnapshot>, SandboxStoreError> {
    store.core().load_message_snapshot(id, read_agent).await
}

pub(super) async fn carry(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    next: &Agent,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    store
        .core()
        .carry_message_checkpoint(row, current, next, session, &CheckpointSource(store))
        .await
        .map_err(storage_error)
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
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    store
        .core()
        .write_message_checkpoint(current, checkpoint, session, &CheckpointSource(store))
        .await
        .map_err(storage_error)
}

pub(in crate::store) async fn write_from_row(
    store: &MongoSandboxStore,
    current: &Agent,
    row: &Document,
    checkpoint: Option<&AgentMessageCheckpoint>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    store
        .core()
        .write_message_checkpoint_from_row(
            current,
            row,
            checkpoint,
            session,
            &CheckpointSource(store),
        )
        .await
        .map_err(storage_error)
}

pub(in crate::store) async fn write_metadata(
    store: &MongoSandboxStore,
    current: &Agent,
    row: &Document,
    update: Document,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    store
        .core()
        .write_message_checkpoint_metadata(current, row, update, session, &CheckpointSource(store))
        .await
        .map_err(storage_error)
}

fn storage_error(error: CheckpointWriteError) -> ApplyError {
    match error {
        CheckpointWriteError::Domain(error) => ApplyError::Domain(error),
        CheckpointWriteError::Driver(error) => ApplyError::Driver(error),
        CheckpointWriteError::Write(error) => classify_write(error),
    }
}

struct CheckpointSource<'a>(&'a MongoSandboxStore);

impl CheckpointWritePort for CheckpointSource<'_> {
    fn lease_record(&self, row: &Document, update_id: &str) -> Document {
        publication::checkpoint_lease_record(row, update_id)
    }

    async fn verify_source(
        &self,
        current: &Agent,
        row: &Document,
        session: &mut ClientSession,
    ) -> Result<(), CheckpointWriteError> {
        super::super::agent_log_segments::ordinary::source(self.0, current, row, session)
            .await
            .map(|_| ())
            .map_err(|error| match error {
                TransactionLogError::Domain(error) => CheckpointWriteError::Domain(error),
                TransactionLogError::Driver(error) => CheckpointWriteError::Driver(error),
            })
    }

    fn envelope_filter(
        &self,
        current: &Agent,
        row: &Document,
    ) -> Result<Document, SandboxStoreError> {
        super::super::agent_capacity_recovery::source::envelope_filter(current, row)
    }

    async fn write_guarded(
        &self,
        current: &Agent,
        generation: u64,
        filter: Document,
        update: Document,
        session: &mut ClientSession,
    ) -> Result<bool, CheckpointWriteError> {
        let result = side_write_with_generation_where(
            &self.0.agents,
            session,
            current.id.as_str(),
            RuntimeGenerationField::AgentConversation,
            generation,
            filter,
            update,
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => CheckpointWriteError::Write(error),
            GuardedWriteError::Invalid(detail) => {
                CheckpointWriteError::Domain(SandboxStoreError::Corrupt(detail))
            }
        })?;
        Ok(matches!(result, TransitionOutcome::Applied))
    }
}
