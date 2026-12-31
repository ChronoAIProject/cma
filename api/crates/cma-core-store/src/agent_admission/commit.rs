//! Commit one Agent admission, and repeat only what is known to have stored nothing.
use cma_kit_mongo::transactions::is_transient;
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::store::{AgentAdmission, AgentAdmissionResult, AgentCreation, SandboxStoreError},
    trigger_domain::LaunchInitiation,
    SandboxId,
};
use mongodb::{
    bson::Timestamp,
    error::{Error, UNKNOWN_TRANSACTION_COMMIT_RESULT},
};
use std::fmt::Display;
use tracing::Instrument as _;

use super::records::{
    existing_admission_reader, reconcile_created, replay_after_duplicate, reused_admission_reader,
    AdmissionReceipt, CreatedEvidence, CreatedReceipt, ReusedReceipt,
};
use crate::{
    admission_retry::AdmissionRetries,
    agent_admission_errors::ApplyError,
    agent_admission_replay_source::ReplaySourcePort,
    agent_inspection_park::settlement::rules::start_repeats,
    agent_log_segments::{
        log_store::LendLogs, read_observation::ReadPort, transaction_scope::TransactionScope,
    },
    transaction_terminal::{guarded::GuardedTerminal as _, publication::commit_transaction},
};

#[doc(hidden)]
pub mod rules;
use rules::{
    admission_wakes, applied_step, commit_step, required, stored_admission, Applied, AppliedStep,
    CommitStep,
};

/// How the caller wants its Agent admitted.
pub struct AdmissionOptions {
    /// Take over a live Agent with the same profile instead of a new one.
    pub reuse_existing: bool,
    /// The profile comes from the catalogue.
    pub catalogue: bool,
    /// The Trigger launch that asks for this Agent.
    pub initiation: Option<LaunchInitiation>,
    /// The claim of the lifecycle operation that asks for this Agent.
    pub lifecycle_token: Option<String>,
}

/// What a read after the commit answers.
pub type AdmissionAnswer = Result<AgentAdmissionResult, SandboxStoreError>;

/// Write the admission on the transaction of this scope, without ending it.
pub type ApplyAdmission<A> = for<'a> fn(
    &'a A,
    &'a AgentAdmission,
    &'a AdmissionOptions,
    &'a mut TransactionScope<'_>,
) -> BoxFuture<'a, Result<AdmissionReceipt, ApplyError>>;

/// Wait for this read within the application's bound, and name the bound when it ends first.
pub type WaitForAnswer<A> = for<'a> fn(
    &'a A,
    &'static str,
    BoxFuture<'static, AdmissionAnswer>,
) -> BoxFuture<'a, Result<AdmissionAnswer, String>>;

/// The steps of an admission that the application still owns.
pub struct AdmissionSteps<A: 'static, P: 'static> {
    pub evidence: &'static CreatedEvidence<A>,
    pub logs: LendLogs<A, P>,
    pub apply: ApplyAdmission<A>,
    pub wait: WaitForAnswer<A>,
    /// No work or authority travels in these hints; the workers discover and claim.
    pub agent_admitted: fn(&A, &SandboxId),
    pub command_admitted: fn(&A, &SandboxId),
}

/// Admit an Agent, trace the end and wake the workers of its Sandbox.
// formal: core — Wake the workers only for an admission that stands. | Tracing span and the wakes of the caller | The hints follow the finished admission. | agent_admission::commit::rules::admission_wakes
pub async fn admit_agent<A: ReplaySourcePort + Clone + Send + 'static, P: ReadPort>(
    store: &A,
    steps: &'static AdmissionSteps<A, P>,
    admission: AgentAdmission,
    options: AdmissionOptions,
) -> Result<AgentAdmissionResult, SandboxStoreError> {
    let span = tracing::debug_span!(
        target: "cma::store::agent_admission::commit",
        "agent_admission"
    );
    let result = Box::pin(commit_admission(store, steps, admission, &options))
        .instrument(span.clone())
        .await;
    tracing::debug!(
        target: "cma::store::agent_admission::commit",
        parent: &span,
        outcome = outcome(&result),
        "Agent admission transaction finished"
    );
    let wakes = admission_wakes(result.is_ok(), options.initiation.is_some());
    if let Ok(result) = &result {
        let sandbox = &result.creation().agent.sandbox_id;
        if wakes.agent {
            (steps.agent_admitted)(store, sandbox);
        }
        if wakes.command {
            (steps.command_admitted)(store, sandbox);
        }
    }
    result
}

// formal: core — Commit only a receipt, repeat only what a known abort left undone, and never admit again what may be stored. | MongoDB driver, clock and the transaction body of the caller | Abort before every other end; the time of a lost key is read before that abort, the time of an unknown commit after its last reply. Also decided by agent_admission::commit::rules::commit_step. | agent_admission::commit::rules::applied_step
async fn commit_admission<A: ReplaySourcePort + Clone + Send + 'static, P: ReadPort>(
    store: &A,
    steps: &'static AdmissionSteps<A, P>,
    admission: AgentAdmission,
    options: &AdmissionOptions,
) -> Result<AgentAdmissionResult, SandboxStoreError> {
    let mut last_transient = None;
    let mut retries = AdmissionRetries::new();
    while retries.next().await {
        let mut session = match (steps.logs)(store).client.start_session().await {
            Ok(session) => session,
            Err(error) => {
                last_transient = Some(repeatable(error)?);
                continue;
            }
        };
        let mut scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) => {
                last_transient = Some(repeatable(error)?);
                continue;
            }
        };
        let applied = (steps.apply)(store, &admission, options, &mut scope).await;
        let session = scope.release();
        let receipt = match applied_step(applied_facts(applied)) {
            AppliedStep::Commit(receipt) => receipt,
            AppliedStep::Refuse(error) => {
                let _ = session.abort_guarded().await;
                return Err(error);
            }
            AppliedStep::Replay => {
                let lost_at = session.operation_time();
                let _ = session.abort_guarded().await;
                return Box::pin(replay_winner(store, steps, admission, lost_at)).await;
            }
            AppliedStep::Unanswered => {
                let _ = session.abort_guarded().await;
                return Err(unavailable(
                    "Agent admission transaction outcome is unavailable",
                ));
            }
            AppliedStep::Repeat(error) => {
                let _ = session.abort_guarded().await;
                last_transient = Some(error.to_string());
                continue;
            }
            AppliedStep::Fail(error) => {
                let _ = session.abort_guarded().await;
                return Err(unavailable(error));
            }
        };
        match commit_step(commit_transaction(session).await) {
            CommitStep::Answer => return Ok(receipt.result()),
            CommitStep::Repeat(error) => last_transient = Some(error.to_string()),
            CommitStep::ReadBack(error) => {
                let at = session.operation_time();
                let error = error.to_string();
                return Box::pin(read_back(store, steps, &admission, receipt, at, error)).await;
            }
            CommitStep::Fail(error) => return Err(unavailable(error)),
        }
    }
    Err(exhausted(last_transient))
}

#[doc(hidden)]
// formal: blocked — Name the result of the body, and both labels of a driver error. | MongoDB driver error labels | Decided by agent_admission::commit::rules::applied_step. The verifier does not see the driver error; the test names every result with each label. | admission_commit::every_result_of_the_body_has_its_step
pub fn applied_facts<R>(result: Result<R, ApplyError>) -> Applied<R, SandboxStoreError, Error> {
    match result {
        Ok(receipt) => Applied::Receipt(receipt),
        Err(ApplyError::Domain(error)) => Applied::Refused(error),
        Err(ApplyError::AgentDuplicate) => Applied::AgentDuplicate,
        Err(ApplyError::Driver(error)) => Applied::Driver {
            unknown_commit: error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT),
            transient: is_transient(&error),
            error,
        },
    }
}

// formal: core — Repeat a transient failure to start, and refuse every other one. | MongoDB driver error | Hand over the label of the error and keep its text. | agent_inspection_park::settlement::rules::start_repeats
fn repeatable(error: Error) -> Result<String, SandboxStoreError> {
    if start_repeats(is_transient(&error)) {
        Ok(error.to_string())
    } else {
        Err(unavailable(error))
    }
}

// formal: core — Refuse a lost key without a time, else read the winner within the bound of the caller. | MongoDB driver time and the wait of the caller | Nothing is read without the time of the lost insert. | agent_admission::commit::rules::required
async fn replay_winner<A: ReplaySourcePort + Clone + Send + 'static, P: ReadPort>(
    store: &A,
    steps: &'static AdmissionSteps<A, P>,
    admission: AgentAdmission,
    lost_at: Option<Timestamp>,
) -> Result<AgentAdmissionResult, SandboxStoreError> {
    let untimed = unavailable("agent admission duplicate replay has no Mongo operation time");
    let lost_at = required(lost_at, untimed)?;
    let winner = stored_winner(store.clone(), steps, admission, lost_at);
    (steps.wait)(store, "agent admission duplicate replay", Box::pin(winner))
        .await
        .map_err(SandboxStoreError::Unavailable)?
}

// formal: core — Answer with the admission that won the key, and refuse a key without one as a duplicate. | MongoDB driver | Read the winner at the time of the lost insert. | agent_admission::commit::rules::required
async fn stored_winner<A: ReplaySourcePort + Clone + Send + 'static, P: ReadPort>(
    store: A,
    steps: &'static AdmissionSteps<A, P>,
    admission: AgentAdmission,
    lost_at: Timestamp,
) -> Result<AgentAdmissionResult, SandboxStoreError> {
    let winner = Box::pin(replay_after_duplicate(
        (steps.logs)(&store),
        &steps.evidence.replay,
        &admission,
        lost_at,
    ))
    .await?;
    required(winner, SandboxStoreError::Duplicate)
}

// formal: blocked — Read an unknown commit back by the receipt that it was meant to store. | Layer 2 creation in the receipt | Decided by agent_admission::commit::rules::stored_admission. Each of the three receipts has its own reader, and none admits again. | admission_commit::an_unknown_commit_is_read_back_and_never_repeated
async fn read_back<A: ReplaySourcePort + Clone + Send + 'static, P: ReadPort>(
    store: &A,
    steps: &'static AdmissionSteps<A, P>,
    admission: &AgentAdmission,
    receipt: AdmissionReceipt,
    at: Option<Timestamp>,
    commit_error: String,
) -> Result<AgentAdmissionResult, SandboxStoreError> {
    match receipt {
        AdmissionReceipt::Created(receipt) => {
            confirm_created(store, steps, receipt, at, commit_error).await
        }
        AdmissionReceipt::Existing(creation) => {
            reconcile_existing(store, steps, admission, *creation, at).await
        }
        AdmissionReceipt::Reused(receipt) => {
            reconcile_reused(store, steps, admission, receipt, at).await
        }
    }
}

/// Unknown legacy reuse reads its receipt without reapplying admission.
// formal: no decision — Wait for the read of the existing Agent within the bound of the caller.
pub async fn reconcile_existing<A: ReplaySourcePort + Clone + Send + 'static, P: ReadPort>(
    store: &A,
    steps: &'static AdmissionSteps<A, P>,
    admission: &AgentAdmission,
    expected: AgentCreation,
    at: Option<Timestamp>,
) -> Result<AgentAdmissionResult, SandboxStoreError> {
    let evidence = &steps.evidence.replay;
    let read = existing_admission_reader(
        (store.clone(), steps.logs),
        evidence,
        admission.clone(),
        expected,
        at,
    )?;
    (steps.wait)(store, "existing Agent admission commit", Box::pin(read))
        .await
        .map_err(SandboxStoreError::Unavailable)?
}

/// Unknown reuse never restarts admission or allocates another publication key.
// formal: no decision — Wait for the read of the reused Agent within the bound of the caller.
pub async fn reconcile_reused<A: ReplaySourcePort + Clone + Send + 'static, P: ReadPort>(
    store: &A,
    steps: &'static AdmissionSteps<A, P>,
    admission: &AgentAdmission,
    receipt: Box<ReusedReceipt>,
    at: Option<Timestamp>,
) -> Result<AgentAdmissionResult, SandboxStoreError> {
    let evidence = &steps.evidence.replay;
    let read = reused_admission_reader(
        (store.clone(), steps.logs),
        evidence,
        admission.clone(),
        receipt,
        at,
    )?;
    (steps.wait)(store, "segmented Agent reuse", Box::pin(read))
        .await
        .map_err(SandboxStoreError::Unavailable)?
}

// formal: blocked — Wait for the read of the new Agent, and keep the commit error when the bound ends first. | Rust formatting | Decided by agent_admission::commit::rules::stored_admission. | admission_commit::an_unknown_commit_is_read_back_and_never_repeated
async fn confirm_created<A: ReplaySourcePort + Clone + Send + 'static, P: ReadPort>(
    store: &A,
    steps: &'static AdmissionSteps<A, P>,
    receipt: Box<CreatedReceipt>,
    at: Option<Timestamp>,
    commit_error: String,
) -> Result<AgentAdmissionResult, SandboxStoreError> {
    let read = stored_creation(store.clone(), steps, receipt, at, commit_error.clone());
    (steps.wait)(store, "agent admission commit", Box::pin(read))
        .await
        .map_err(|deadline| unavailable(format!("{deadline}; ambiguous commit: {commit_error}")))?
}

// formal: core — Answer with the new Agent only when everything of its admission is stored. | MongoDB driver and Rust formatting | Read all rows of the receipt at the commit time, and keep the commit error for a refusal. | agent_admission::commit::rules::stored_admission
async fn stored_creation<A: ReplaySourcePort + Clone + Send + 'static, P: ReadPort>(
    store: A,
    steps: &'static AdmissionSteps<A, P>,
    receipt: Box<CreatedReceipt>,
    at: Option<Timestamp>,
    commit_error: String,
) -> Result<AgentAdmissionResult, SandboxStoreError> {
    let stored = Box::pin(reconcile_created(
        (steps.logs)(&store),
        steps.evidence,
        &receipt,
        at,
    ))
    .await?;
    let unknown = unavailable(format!(
        "agent admission commit remained unknown: {commit_error}"
    ));
    stored_admission(receipt.creation, stored, unknown).map(AgentAdmissionResult::Created)
}

#[doc(hidden)]
// formal: blocked — Name the end of an admission for its trace. | Layer 2 admission result and store error | A new Agent, an existing one and a refused attribution have their own names; every other refusal is unconfirmed. | admission_commit::every_end_has_its_name
pub fn outcome(result: &Result<AgentAdmissionResult, SandboxStoreError>) -> &'static str {
    match result {
        Ok(AgentAdmissionResult::Created(_)) => "created",
        Ok(AgentAdmissionResult::Existing(_)) => "existing",
        Err(SandboxStoreError::FirstMessageAttributionInvalid) => "refused",
        Err(_) => "unconfirmed",
    }
}

#[doc(hidden)]
// formal: blocked — Report the used retry budget with the last transient error. | Rust formatting | The last error keeps its text, and an attempt without one is named so. | admission_commit::a_used_budget_names_its_last_error
pub fn exhausted(last_transient: Option<String>) -> SandboxStoreError {
    unavailable(format!(
        "agent admission transaction exhausted its retry budget: {}",
        last_transient.unwrap_or_else(|| "no driver result".into())
    ))
}

// formal: blocked — Report an error as an unavailable store with its text. | Rust Display and String | The text is copied unchanged. | admission_commit::every_result_of_the_body_ends_its_transaction
fn unavailable(error: impl Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
