//! Commit or abort one publication snapshot, including prepared eligibility.
pub(in crate::store) use super::prepared_replay::publish_startup_ready;
use super::*;
use crate::store::transaction_terminal::{
    with_member_permit, AdmittedTransaction, GuardedTerminal as _,
};
use crate::store::PUBLISH_CONNECTION_DEADLINE;
use cma_core_store::agent_worker_transaction::contention;
use layer2_core::agent_ownership::{execution_owner, STORE_DEADLINE_MS};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

use crate::store::agent_capacity_recovery::observations::{cohort, Outcome, Stage};
use crate::store::agent_write_coordination::CLEANUP_RETRY_DEADLINE;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{
    AgentStartupReady, AgentWorkPublication, AgentWorkPublicationParents, PreparedAgentOpenContext,
};

pub(super) type PreparedPublication<'a> = (&'a PreparedAgentOpenContext, &'a AgentStartupReady);

#[derive(Default)]
pub(super) struct PublicationGuards<'a> {
    pub(super) rebuild_parents: Option<&'a AgentWorkPublicationParents>,
    pub(super) skill_result: Option<&'a layer2_core::sandbox::store::AgentSkillResultGuard>,
    pub(super) adoption: Option<&'a pending_adoption::Prepared>,
    pub(super) adoption_not_selected: bool,
    pub(super) observed_connection: Option<AgentWorkPublicationParents>,
}

enum Completion {
    Published,
    PreparedIneligible,
    KnownAborted,
}

#[derive(Clone, Copy)]
enum Attempts {
    KeepProposal,
    Connection(AgentWorkPublicationParents),
    Rebuild(AgentWorkPublicationParents),
}

pub(in crate::store) async fn commit_connection(
    store: &MongoSandboxStore,
    mutation: AgentWorkMutation,
    parents: AgentWorkPublicationParents,
) -> Result<(), SandboxStoreError> {
    match run(
        store,
        mutation,
        None,
        None,
        Attempts::Connection(parents),
        None,
    )
    .await?
    {
        Completion::Published => Ok(()),
        _ => Err(SandboxStoreError::Conflict),
    }
}

pub(super) async fn commit(
    store: &MongoSandboxStore,
    mutation: AgentWorkMutation,
    observed: Option<PreparedPublication<'_>>,
    repeated_marker: Option<&AgentLogEntry>,
    skill_guard: Option<&layer2_core::sandbox::store::AgentSkillResultGuard>,
) -> Result<bool, SandboxStoreError> {
    match run(
        store,
        mutation,
        observed,
        repeated_marker,
        Attempts::KeepProposal,
        skill_guard,
    )
    .await?
    {
        Completion::Published => Ok(true),
        Completion::PreparedIneligible => Ok(false),
        Completion::KnownAborted => Err(SandboxStoreError::Conflict),
    }
}

pub(in crate::store) async fn commit_repeated_failure(
    store: &MongoSandboxStore,
    retry: &layer2_core::sandbox::store::AgentRepeatedFailure,
) -> Result<(), SandboxStoreError> {
    commit(
        store,
        retry.mutation.clone(),
        None,
        Some(&retry.marker),
        None,
    )
    .await
    .map(|_| ())
}

pub(super) async fn try_publish(
    store: &MongoSandboxStore,
    mutation: AgentWorkMutation,
    parents: AgentWorkPublicationParents,
) -> Result<AgentWorkPublication, SandboxStoreError> {
    match run(
        store,
        mutation,
        None,
        None,
        Attempts::Rebuild(parents),
        None,
    )
    .await?
    {
        Completion::Published => Ok(AgentWorkPublication::Published),
        Completion::KnownAborted => Ok(AgentWorkPublication::KnownAborted),
        Completion::PreparedIneligible => Err(SandboxStoreError::InvalidTransaction(
            "ordinary work publication cannot require prepared admission",
        )),
    }
}

enum TransactionAttempt {
    Retry(mongodb::error::Error),
    StagePending(Box<pending_adoption::Source>),
    Finished(Completion),
    Commit(CommitOutcome),
}

// All publication callers await the same transaction future. Allocate it here
// to keep independent copies of its state off the callers' poll frames.
#[inline(never)]
fn run<'a>(
    store: &'a MongoSandboxStore,
    mutation: AgentWorkMutation,
    observed: Option<PreparedPublication<'a>>,
    repeated_marker: Option<&'a AgentLogEntry>,
    attempts: Attempts,
    skill_guard: Option<&'a layer2_core::sandbox::store::AgentSkillResultGuard>,
) -> BoxFuture<'a, Result<Completion, SandboxStoreError>> {
    Box::pin(run_transaction(
        store,
        mutation,
        observed,
        repeated_marker,
        attempts,
        skill_guard,
    ))
}

async fn run_transaction(
    store: &MongoSandboxStore,
    mutation: AgentWorkMutation,
    observed: Option<PreparedPublication<'_>>,
    repeated_marker: Option<&AgentLogEntry>,
    attempts: Attempts,
    skill_guard: Option<&layer2_core::sandbox::store::AgentSkillResultGuard>,
) -> Result<Completion, SandboxStoreError> {
    let (limit, parents, observed_connection) = match attempts {
        Attempts::KeepProposal => (TRANSACTION_ATTEMPTS, None, None),
        Attempts::Connection(parents) => (TRANSACTION_ATTEMPTS, None, Some(parents)),
        Attempts::Rebuild(parents) => (TRANSACTION_ATTEMPTS, Some(parents), None),
    };
    ensure_append_batch_size(mutation.agent_logs.len())?;
    let mut timing = contention::PublicationTiming::new(&mutation);
    let deadline = CLEANUP_RETRY_DEADLINE.try_with(|deadline| *deadline).ok();
    let publish_cutoff = PUBLISH_CONNECTION_DEADLINE.try_with(|cutoff| *cutoff).ok();
    let admission = store.agent_ownership.as_deref().and_then(|ownership| {
        let owner = execution_owner()?;
        (owner.agent_id == mutation.agent.id && ownership.uses_member_admission(&owner.instance_id))
            .then_some((ownership, owner.instance_id))
    });
    let admission_deadline = admission.as_ref().map(|_| {
        let store_deadline = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
        store_deadline
            .min(publish_cutoff.unwrap_or(store_deadline))
            .min(deadline.unwrap_or(store_deadline))
    });
    let lock_writer = || async {
        match admission_deadline.or(deadline) {
            Some(deadline) => store
                .agent_writes
                .lock_until(&mutation.agent.id, deadline)
                .await
                .ok_or(SandboxStoreError::Conflict),
            None => Ok(store.agent_writes.lock(&mutation.agent.id).await),
        }
    };
    let mut writer = lock_writer().await?;
    timing.acquired();
    let mut history_cache = publication_history::AttemptHistory::default();
    let mut last_transient = None;
    let jitter = uuid::Uuid::new_v4().as_u128() as u64;
    let mut staged = None;
    let mut adoption_not_selected = false;
    let mut attempt = 0;
    while attempt < limit {
        timing.attempt();
        let backoff = contention::backoff(attempt, jitter);
        if let Some(until) = admission_deadline {
            timeout_at(until, backoff)
                .await
                .map_err(|_| SandboxStoreError::Conflict)?;
        } else {
            backoff.await;
        }
        attempt += 1;
        if deadline.is_some_and(|deadline| tokio::time::Instant::now() >= deadline) {
            return Err(SandboxStoreError::Conflict);
        }
        let permit = match (&admission, admission_deadline) {
            (Some((ownership, member)), Some(until)) => ownership
                .admit_member_write(member, until, "publish_connection")
                .await
                .map_err(|_| SandboxStoreError::Conflict)?,
            _ => None,
        };
        let opening = store.client.start_session();
        let opened = if let Some(until) = admission_deadline {
            timeout_at(until, opening)
                .await
                .map_err(|_| SandboxStoreError::Conflict)?
        } else {
            opening.await
        };
        let session = match opened {
            Ok(session) => session,
            Err(error) if positively_aborted(&error) => {
                last_transient = Some(error);
                continue;
            }
            Err(error) => return Err(SandboxStoreError::Unavailable(error.to_string())),
        };
        let mut session = crate::store::transaction_terminal::GuardedSession::from(session);
        let guarding = permit.map(|permit| AdmittedTransaction::new(permit, &session));
        let mut commit_receipt = None;
        let transaction = with_member_permit(guarding, async {
            let scope = match TransactionScope::start(&mut session).await {
                Ok(scope) => scope,
                Err(error) => {
                    if positively_aborted(&error) {
                        return Ok(TransactionAttempt::Retry(error));
                    }
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            };
            let publication = Box::pin(apply_publication_observed(
                store,
                &mutation,
                observed,
                repeated_marker,
                &mut history_cache,
                PublicationGuards {
                    rebuild_parents: parents.as_ref(),
                    skill_result: skill_guard,
                    adoption: staged.as_ref(),
                    adoption_not_selected,
                    observed_connection,
                },
                scope,
            ))
            .await;
            let receipt = match publication {
                Ok(receipt) => receipt,
                Err(ApplyError::StagePending(source)) => {
                    session
                        .abort_guarded()
                        .await
                        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
                    return Ok(TransactionAttempt::StagePending(source));
                }
                Err(ApplyError::PendingReplayed) => {
                    session
                        .abort_guarded()
                        .await
                        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
                    cohort(Stage::Completed, Outcome::Replay);
                    return Ok(TransactionAttempt::Finished(Completion::Published));
                }
                Err(ApplyError::PreparedIneligible) => {
                    let _ = session.abort_guarded().await;
                    return Ok(TransactionAttempt::Finished(Completion::PreparedIneligible));
                }
                Err(ApplyError::StaleProposal) => {
                    let _ = session.abort_guarded().await;
                    contention::diagnose(
                        &mutation,
                        contention::PublicationFailure::KnownAbortedCas,
                    );
                    return Ok(TransactionAttempt::Finished(Completion::KnownAborted));
                }
                Err(ApplyError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    if staged.is_some() {
                        cohort(Stage::Blocked, Outcome::Refused);
                    }
                    return Err(error);
                }
                Err(ApplyError::Driver(error)) if positively_aborted(&error) => {
                    let _ = session.abort_guarded().await;
                    contention::diagnose_write_conflict(&mutation, &error);
                    return Ok(TransactionAttempt::Retry(error));
                }
                Err(ApplyError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            };
            #[cfg(test)]
            if receipt.pending_adoption() {
                use pending_adoption::test_hooks::{self, Boundary};
                test_hooks::stop(&store.agents.namespace().db, Boundary::BeforeCommit).await;
            }
            if staged
                .as_ref()
                .is_some_and(|prepared| !prepared.lease_live())
            {
                if let Err(error) = session.abort_guarded().await {
                    tracing::warn!(error_kind = ?error.kind, "Expired pending publication abort was not acknowledged");
                }
                cohort(Stage::Blocked, Outcome::KnownAbort);
                return Err(pending_adoption::witness::unavailable());
            }
            // Once commit is sent, the original transaction must settle or
            // reconcile even if the work lease expires while waiting for Mongo.
            if deadline.is_some_and(|deadline| Instant::now() >= deadline)
                || admission_deadline.is_some_and(|deadline| Instant::now() >= deadline)
            {
                let _ = session.abort_guarded().await;
                return Err(SandboxStoreError::Conflict);
            }
            commit_receipt = Some(receipt);
            Ok(TransactionAttempt::Commit(
                commit_transaction(&mut session).await,
            ))
        });
        let result = if let Some(until) = admission_deadline {
            match timeout_at(until, transaction).await {
                Ok(result) => result?,
                Err(_) if commit_receipt.is_some() => TransactionAttempt::Commit(
                    CommitOutcome::Unknown(mongodb::error::Error::custom(
                        "Agent connection publication exceeded its deadline after commit started",
                    )),
                ),
                Err(_) => return Err(SandboxStoreError::Conflict),
            }
        } else {
            transaction.await?
        };
        let outcome = match result {
            TransactionAttempt::Retry(error) => {
                last_transient = Some(error);
                continue;
            }
            TransactionAttempt::StagePending(source) => {
                drop(writer);
                staged = pending_adoption::prepare(store, *source).await?;
                writer = lock_writer().await?;
                adoption_not_selected = staged.is_none();
                attempt -= 1;
                continue;
            }
            TransactionAttempt::Finished(completion) => return Ok(completion),
            TransactionAttempt::Commit(outcome) => outcome,
        };
        let receipt = commit_receipt.expect("publication commit has its receipt");
        let previous_revision = mutation.expected_agent_revision;
        match outcome {
            CommitOutcome::Committed => {
                if receipt.pending_adoption() {
                    cohort(Stage::Completed, Outcome::Committed);
                }
                history_cache.committed(&store.retry_audits);
                timing.committed();
                if let Some((observed, _)) = observed {
                    contention::diagnose_prepared_commit(&mutation, observed);
                }
                crate::telemetry::work::admission_writer_committed(
                    &receipt.agent,
                    previous_revision,
                    &receipt.logs,
                    "agent_work",
                    "committed",
                );
                crate::telemetry::work::published(&receipt.logs, "committed");
                notify_retirement(store, &receipt);
                return Ok(Completion::Published);
            }
            CommitOutcome::Retry(error) => {
                contention::diagnose_write_conflict(&mutation, &error);
                last_transient = Some(error);
            }
            CommitOutcome::Unknown(error) => {
                contention::diagnose(&mutation, contention::PublicationFailure::UnknownCommit);
                if receipt.pending_adoption() {
                    cohort(Stage::Blocked, Outcome::Unknown);
                }
                let snapshot_time = session.operation_time().ok_or_else(|| {
                    SandboxStoreError::Unavailable(format!(
                        "agent work publication commit remained unknown without an operation time: {error}"
                    ))
                })?;
                let commit_error = error.to_string();
                let unresolved_error = commit_error.clone();
                let store = store.clone();
                return wait_for_reconciliation("agent work publication commit", async move {
                    if Box::pin(
                        super::super::agent_worker_reconcile::reconcile_publication_after_unknown(
                            &store,
                            &receipt,
                            snapshot_time,
                        ),
                    )
                    .await?
                    {
                        if receipt.pending_adoption() {
                            cohort(Stage::Completed, Outcome::Replay);
                        }
                        crate::telemetry::work::admission_writer_committed(
                            &receipt.agent,
                            previous_revision,
                            &receipt.logs,
                            "agent_work",
                            "reconciled",
                        );
                        crate::telemetry::work::published(&receipt.logs, "reconciled");
                        notify_retirement(&store, &receipt);
                        Ok(Completion::Published)
                    } else {
                        Err(SandboxStoreError::Unavailable(format!(
                            "agent work publication commit remained unknown: {unresolved_error}"
                        )))
                    }
                })
                .await
                .map_err(|deadline| {
                    SandboxStoreError::Unavailable(format!(
                        "{deadline}; ambiguous commit: {commit_error}"
                    ))
                })?;
            }
            CommitOutcome::Failed(error) => {
                return Err(SandboxStoreError::Unavailable(error.to_string()));
            }
        }
    }
    match attempts {
        Attempts::KeepProposal | Attempts::Connection(_) => {
            Err(contention::exhausted(&mutation, last_transient.as_ref()))
        }
        Attempts::Rebuild(_) => Ok(Completion::KnownAborted),
    }
}

fn positively_aborted(error: &mongodb::error::Error) -> bool {
    is_transient(error) && !error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT)
}

fn notify_retirement(store: &MongoSandboxStore, receipt: &PublicationReceipt) {
    if receipt.retirement_woken {
        tracing::debug!(sandbox_id = %receipt.agent.sandbox_id, "Last Agent stop woke retirement");
        store.notify_sandbox_admitted(&receipt.agent.sandbox_id);
    }
}
