//! Commit one Sandbox lifecycle phase with its Agents, logs and events.
//!
//! The logs, the checkpoint capture, the Agent owners and the usage belong to
//! other owners. They are passed as functions and run in the same transaction.

use std::collections::BTreeSet;
use std::time::Duration;

use super::reconciliation::{LifecycleReadback, LifecycleReceipt};
use super::segmented::SegmentedChange;
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::agent_log_segments::writer_plan::AppendCapacity;
use crate::lifecycle_execution::cleanup::CleanupRestoreRecords;
use crate::sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS;
use crate::sandbox_transactions::phase_write::{
    observe_commit, observe_failure, store_error, unavailable,
};
use crate::sandbox_transactions::phase_write_rules::{phase_next, PhaseNext};
use crate::sandbox_transactions::retained_agents::LogAppend;
use crate::sandbox_transactions::ApplyError;
use crate::transaction_terminal::publication::{commit_transaction, CommitOutcome};
use crate::transaction_terminal::{run_admitted, GuardedSession, GuardedTerminal as _};
use crate::CoreStore;
use cma_operation_runner::agent_ownership::member_admission::{
    admit_session_members, AdmittedOpenError, MemberAdmission,
};
use cma_operation_runner::fenced_timeout::OperationContext;
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::STORE_DEADLINE_MS;
use layer2_core::sandbox::store::{SandboxLifecycleMutation, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, AgentLogEntry, Sandbox, SandboxEvent, SandboxEventKind, Workspace,
};
use layer2_core::SandboxId;
use mongodb::bson::{Document, Timestamp};
use mongodb::ClientSession;
use tokio::time::Instant;

#[doc(hidden)]
pub mod rules;
pub mod staging;
use rules::{next_attempt, AttemptCause, AttemptNext, Attempts};

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;
type Readback<T> = BoxFuture<'static, T>;

/// One change of a Sandbox and what else its transaction must hold.
#[derive(Clone, Copy)]
pub struct LifecycleChange<'a> {
    pub mutation: &'a SandboxLifecycleMutation,
    /// The operation whose unpublished source this change ends.
    pub recovery: Option<&'a OperationContext>,
}

/// A change has no effect, or an Agent owner must be admitted first.
#[derive(Debug)]
pub enum LifecycleError {
    Apply(ApplyError),
    NeedMembers(Vec<String>),
}

impl From<ApplyError> for LifecycleError {
    // formal: no decision — Keep the refusal or the driver error.
    fn from(error: ApplyError) -> Self {
        Self::Apply(error)
    }
}

/// The steps of the other owners. `L` is a complete, audited Agent log.
pub struct LifecycleCalls<S: LifecycleReadback, L> {
    /// Name the owners whose Agents this change opens again.
    pub reopened_members: fn(&S, &SandboxLifecycleMutation) -> Vec<String>,
    /// The local permits for writes to member rows.
    pub admission: fn(&S) -> Option<&MemberAdmission>,
    pub read_agents:
        for<'a, 's> fn(&'a S, &'a SandboxId, &'a mut TransactionScope<'s>) -> Step<'a, Vec<Agent>>,
    pub read_workspaces: for<'a, 's> fn(
        &'a S,
        &'a SandboxId,
        &'a mut TransactionScope<'s>,
    ) -> Step<'a, Vec<Workspace>>,
    /// Fence the rows of a checkpoint that this change begins.
    pub fence_checkpoint_in_scope: for<'a, 's> fn(
        &'a S,
        (&'a Sandbox, &'a Sandbox),
        &'a [Agent],
        &'a mut TransactionScope<'s>,
    ) -> Step<'a, ()>,
    pub fence_checkpoint: for<'a> fn(
        &'a S,
        (&'a Sandbox, &'a Sandbox),
        &'a [Agent],
        &'a mut ClientSession,
    ) -> Step<'a, ()>,
    pub sandbox_fields: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
    pub agent_fields: fn(&Agent) -> Result<Document, SandboxStoreError>,
    pub publish_segments: for<'a, 's> fn(
        &'a S,
        &'a mut TransactionScope<'s>,
        SegmentedChange<'a>,
    ) -> Step<'a, S::Segment>,
    pub segment_logs: fn(&S::Segment) -> &[AgentLogEntry],
    pub read_log: for<'a> fn(&'a S, &'a mut ClientSession, &'a Agent) -> Step<'a, L>,
    pub entry_count: fn(&L) -> u64,
    pub append: fn(
        (&Agent, &Agent),
        &[AgentLogEntry],
        AppendCapacity,
        L,
    ) -> Result<LogAppend, SandboxStoreError>,
    /// Fence the owners whose Agents this change opens again.
    pub fence_reopened_owners: for<'a> fn(
        &'a S,
        &'a SandboxLifecycleMutation,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), LifecycleError>>,
    pub record_saved: for<'a> fn(&'a S, &'a mut ClientSession, &'a Sandbox, u64) -> Step<'a, ()>,
    pub append_event: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a SandboxId,
        String,
        SandboxEventKind,
    ) -> Step<'a, SandboxEvent>,
    /// Wait for a readback within the shared limit. The error names the limit.
    pub wait: fn(
        Readback<Result<(), SandboxStoreError>>,
    ) -> Readback<Result<Result<(), SandboxStoreError>, String>>,
}

/// How one transaction of the change ended.
enum Attempt<Segment> {
    Committed,
    /// It is known to have no effect.
    Contended(mongodb::error::Error),
    NeedsMembers(Vec<String>),
    Unknown(
        Box<LifecycleReceipt<Segment>>,
        Option<Timestamp>,
        mongodb::error::Error,
    ),
}

// formal: core — Repeat only a transaction that a transient error ended. | sandbox_transactions::phase_write_rules::phase_next
fn failed_attempt<Segment>(error: ApplyError) -> Result<Attempt<Segment>, SandboxStoreError> {
    match (phase_next(observe_failure(&error)), error) {
        (PhaseNext::Retry, ApplyError::Driver(error)) => Ok(Attempt::Contended(error)),
        (_, error) => Err(store_error(error)),
    }
}

impl CoreStore {
    /// Commit the change once, or report why it has no effect.
    ///
    /// A failure before the commit and an acknowledged abort have no effect, so
    /// the transaction runs again. An unknown commit is only read back.
    // formal: blocked — Run the transaction, admit new owners between two attempts and read an unknown commit back. | MongoDB driver, Tokio clock and async function | Decided by lifecycle_transaction::commit::rules::next_attempt. | lifecycle_commit::an_unopened_session_stages_nothing
    pub async fn commit_lifecycle<S, L: Send>(
        &self,
        store: &S,
        change: LifecycleChange<'_>,
        calls: &LifecycleCalls<S, L>,
    ) -> Result<(), SandboxStoreError>
    where
        S: LifecycleReadback + CleanupRestoreRecords + Clone + 'static,
    {
        let mut members = BTreeSet::from_iter((calls.reopened_members)(store, change.mutation));
        let deadline = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
        let mut spent = Attempts::default();
        loop {
            let ended = self
                .attempt_lifecycle(store, change, (&members, deadline), calls)
                .await?;
            let (cause, reason) = match ended {
                Attempt::Committed => return Ok(()),
                Attempt::Unknown(receipt, time, error) => {
                    return self
                        .confirm_lifecycle(store, *receipt, time, error, calls)
                        .await;
                }
                Attempt::Contended(error) => (AttemptCause::Contention, Some(error)),
                Attempt::NeedsMembers(missing) => {
                    members.extend(missing);
                    (AttemptCause::Members, None)
                }
            };
            match next_attempt(spent, TRANSACTION_ATTEMPTS, cause) {
                AttemptNext::Run {
                    spent: next,
                    delay_ms,
                } => {
                    spent = next;
                    if let Some(delay_ms) = delay_ms {
                        // A competing writer needs time to settle.
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    }
                }
                AttemptNext::Stop => {
                    // Every attempt failed before its commit or was aborted by
                    // MongoDB. Definite contention lets the worker release only
                    // its unchanged lifecycle lease and observe again.
                    if let Some(reason) = reason {
                        tracing::warn!(
                            %reason,
                            "Sandbox lifecycle contention exhausted the bounded retry budget"
                        );
                    }
                    return Err(SandboxStoreError::Conflict);
                }
            }
        }
    }

    // formal: blocked — Start, stage and commit once, and abort a change that was not staged. | MongoDB driver and async function | Decided by sandbox_transactions::phase_write_rules::phase_next. | lifecycle_commit::an_unanswered_start_stages_nothing
    async fn attempt_lifecycle<S, L: Send>(
        &self,
        store: &S,
        change: LifecycleChange<'_>,
        (members, deadline): (&BTreeSet<String>, Instant),
        calls: &LifecycleCalls<S, L>,
    ) -> Result<Attempt<S::Segment>, SandboxStoreError>
    where
        S: LifecycleReadback + CleanupRestoreRecords,
    {
        let members: Vec<&str> = members.iter().map(String::as_str).collect();
        let (client, gate) = (self.database().client(), (calls.admission)(store));
        let opened = admit_session_members::<GuardedSession>(
            client,
            gate,
            &members,
            deadline,
            "sandbox_lifecycle",
        );
        let (mut session, admission) = match opened.await {
            Ok(opened) => opened,
            Err(error @ AdmittedOpenError::Timeout) => {
                return failed_attempt(ApplyError::Domain(error.into_store()));
            }
            Err(AdmittedOpenError::Driver(error)) => {
                return failed_attempt(ApplyError::Driver(error));
            }
        };
        run_admitted(admission, || async {
            let scope = match TransactionScope::start(&mut session).await {
                Ok(scope) => scope,
                Err(error) => return failed_attempt(ApplyError::Driver(error)),
            };
            let receipt = match self.stage_lifecycle(store, change, scope, calls).await {
                Ok(receipt) => receipt,
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    return match error {
                        LifecycleError::NeedMembers(missing) => Ok(Attempt::NeedsMembers(missing)),
                        LifecycleError::Apply(error) => failed_attempt(error),
                    };
                }
            };
            let committed = commit_transaction(&mut session).await;
            match (phase_next(observe_commit(&committed)), committed) {
                (_, CommitOutcome::Committed) => Ok(Attempt::Committed),
                (PhaseNext::Retry, CommitOutcome::Retry(error)) => Ok(Attempt::Contended(error)),
                (PhaseNext::ReadBack, CommitOutcome::Unknown(error)) => Ok(Attempt::Unknown(
                    Box::new(receipt),
                    session.operation_time(),
                    error,
                )),
                (
                    _,
                    CommitOutcome::Unknown(error)
                    | CommitOutcome::Retry(error)
                    | CommitOutcome::Failed(error),
                ) => Err(unavailable(error)),
            }
        })
        .await
    }

    /// Read an unknown commit back under the shared limit.
    #[doc(hidden)]
    // formal: blocked — Wait for the readback and name the commit error when it does not finish. | MongoDB snapshot session and Tokio task | No choice here. The reader confirms every recorded effect. | lifecycle_commit::an_untimed_commit_stays_unknown
    pub async fn confirm_lifecycle<S: LifecycleReadback + Clone + 'static, L>(
        &self,
        store: &S,
        receipt: LifecycleReceipt<S::Segment>,
        time: Option<Timestamp>,
        error: mongodb::error::Error,
        calls: &LifecycleCalls<S, L>,
    ) -> Result<(), SandboxStoreError> {
        let error = error.to_string();
        let reader = self.lifecycle_commit_reader(store.clone(), receipt, time, &error)?;
        (calls.wait)(Box::pin(reader)).await.map_err(|limit| {
            SandboxStoreError::Unavailable(format!("{limit}; ambiguous commit: {error}"))
        })?
    }
}
