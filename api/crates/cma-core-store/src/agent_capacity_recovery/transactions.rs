//! One accepted-work attempt per exclusive transaction. An uncertain commit
//! never repeats the mutation or authorizes a runtime attachment/acknowledgement.
use super::{
    admission::{self, AdmissionRequest, AdmittedRecovery},
    authority::{self, RecoveryAuthority, RecoveryStore},
    commit_result::{recovery_commit_result, RecoveryCommit},
    observations, receipts,
    records::result_phase,
    settlement::{self, ClaimRequest, LiveAgents},
};
use crate::{
    agent_log_segments::{
        capture::CaptureStore,
        log_store::SegmentLogStore,
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::{rules::stored_exactly, PublicationStore},
        TransactionLogError,
    },
    transaction_terminal::{guarded::GuardedTerminal as _, publication::commit_transaction},
};
use layer2_core::sandbox::{
    agent_capacity_recovery::{
        ports::{ClaimOutcome, CommitOutcome, RecoveryError, RecoveryLookup},
        service::CapacityRecoveryFeatures,
        state::{RecoveryClaim, RecoveryConfirmation, RecoveryRequest, RecoveryWork},
    },
    store::SandboxStoreError,
};
use mongodb::ClientSession;

#[doc(hidden)]
pub mod rules;
use rules::{accepted_answer, admission_switch, claim_answer, repeated_completion, Accepted};

/// The caller stages the original S4 admission/bootstrap before this atomic
/// attempt. Process admission is independently closed by default; accepted-work
/// settlement below deliberately does not consult this switch.
// formal: core — Refuse new work behind a closed switch before any session starts. | MongoDB driver | Write the admission in one exclusive transaction and count its outcome. | agent_capacity_recovery::transactions::rules::admission_switch
pub async fn admit_recovery<S: PublicationStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    input: AdmissionRequest<'_>,
    features: CapacityRecoveryFeatures,
) -> Result<CommitOutcome<AdmittedRecovery>, RecoveryError> {
    admission_switch(features.enabled).map_err(|_| RecoveryError::Disabled)?;
    let mut session = start_session(store.log).await?;
    let mut scope = begin(&mut session).await?;
    let result = admission::persist_admission(store, input, &mut scope).await;
    let outcome = finish(scope.release(), result).await;
    observations::commit(observations::Stage::Admitted, &outcome);
    outcome
}

/// The caller obtains fresh resource authority for each call. This read does
/// not authorize a new logical admission: absence always remains Unknown.
// formal: core — Show the recorded work of this request and leave an absent one unknown. | Layer 2 lookup | Box the recorded work for the domain. | agent_capacity_recovery::transactions::rules::accepted_answer
pub async fn lookup_accepted<S: CaptureStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    authorized: &dyn RecoveryAuthority,
    request: &RecoveryRequest,
) -> Result<RecoveryLookup, RecoveryError> {
    let stored = read_accepted(store, authorized, request).await?;
    Ok(match accepted_answer(stored) {
        Accepted::Recorded(work) => RecoveryLookup::Recorded(Box::new(work)),
        Accepted::Unknown => RecoveryLookup::Unknown,
    })
}

// formal: no decision — Ask the authority for this request, read its result in one transaction and ask the authority again.
async fn read_accepted<S: CaptureStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    authorized: &dyn RecoveryAuthority,
    request: &RecoveryRequest,
) -> Result<Option<RecoveryWork>, RecoveryError> {
    request.validate()?;
    authorized.require_request(request).map_err(error)?;
    let mut session = start_session(store.log).await?;
    let mut scope = begin(&mut session).await?;
    let result = async {
        let current =
            authority::capture(&store.lineage, authorized, &request.agent_id, &mut scope).await?;
        let agent = current.context()?.agent;
        let stored = receipts::read(store.log, store.core, agent, request, &mut scope).await?;
        authority::require(authorized)?;
        Ok::<_, TransactionLogError>(stored)
    }
    .await;
    // There have been no writes or commit attempts. A read-abort error does not
    // turn absence into a known-aborted *publication*.
    let _ = scope.release().abort_guarded().await;
    Ok(result.map_err(error)?.map(|stored| stored.work))
}

/// Reconcile the original attempted work, never a result reconstructed with a
/// replacement lease or timestamp. Call with newly acquired current authority.
// formal: core — Confirm only exactly the attempted work and leave everything else unknown. | Layer 2 recovery work and metrics recorder | Read the recorded work again and count a repeated completion. Also decided by agent_capacity_recovery::transactions::rules::repeated_completion. | agent_log_segments::writer_commit::rules::stored_exactly
pub async fn reconcile<S: CaptureStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    authorized: &dyn RecoveryAuthority,
    expected: &RecoveryWork,
) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
    expected.validate()?;
    let found = read_accepted(store, authorized, &expected.request).await?;
    let recorded = stored_exactly(found.as_ref(), expected, <RecoveryWork as PartialEq>::eq);
    if repeated_completion(result_phase(expected.phase), recorded) {
        observations::cohort(
            observations::Stage::Completed,
            observations::Outcome::Replay,
        );
    }
    Ok(match found {
        Some(actual) if recorded => CommitOutcome::Recorded(actual),
        _ => CommitOutcome::Unknown,
    })
}

// formal: core — Propose a claim only after its commit. | MongoDB driver | Claim in one exclusive transaction and report a known abort as unavailable. | agent_capacity_recovery::transactions::rules::claim_answer
pub async fn claim<S: PublicationStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    live_agents: LiveAgents<S>,
    input: ClaimRequest<'_>,
) -> Result<ClaimOutcome, RecoveryError> {
    let mut session = start_session(store.log).await?;
    let mut scope = begin(&mut session).await?;
    let result = settlement::claim(store, live_agents, input, &mut scope).await;
    let commit = resolve(scope.release(), result).await?;
    claim_answer(commit, ClaimOutcome::Unknown).map_err(|_| RecoveryError::Unavailable)
}

// formal: no decision — Complete the work in one exclusive transaction and count its outcome.
pub async fn complete<S: PublicationStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    live_agents: LiveAgents<S>,
    authorized: &dyn RecoveryAuthority,
    claim: &RecoveryClaim,
    confirmation: &RecoveryConfirmation,
    now: &str,
) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
    let mut session = start_session(store.log).await?;
    let mut scope = begin(&mut session).await?;
    let result = settlement::complete(
        store,
        live_agents,
        authorized,
        claim,
        confirmation,
        now,
        &mut scope,
    )
    .await;
    let outcome = finish(scope.release(), result).await;
    observations::commit(observations::Stage::Completed, &outcome);
    outcome
}

// formal: no decision — Give the lease back in one exclusive transaction.
pub async fn retry<S: PublicationStore<Identity = TransactionIdentity>>(
    store: &RecoveryStore<'_, S>,
    live_agents: LiveAgents<S>,
    authorized: &dyn RecoveryAuthority,
    claim: &RecoveryClaim,
    now: &str,
    retry_at: &str,
) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
    let mut session = start_session(store.log).await?;
    let mut scope = begin(&mut session).await?;
    let result = settlement::retry(
        store,
        live_agents,
        authorized,
        claim,
        now,
        retry_at,
        &mut scope,
    )
    .await;
    finish(scope.release(), result).await
}

// formal: blocked — Start one session of the application's client. | MongoDB driver | The driver starts the session, and every refusal of it is unavailable. | recovery_transactions::every_accepted_call_aborts_after_a_refusal
async fn start_session(store: &impl SegmentLogStore) -> Result<ClientSession, RecoveryError> {
    let session = store.client().start_session().await;
    session.map_err(|_| RecoveryError::Unavailable)
}

// formal: blocked — Begin one exclusive transaction on this session. | MongoDB driver | The driver starts the transaction, and every refusal of it is unavailable. | recovery_transactions::every_accepted_call_aborts_after_a_refusal
async fn begin(session: &mut ClientSession) -> Result<TransactionScope<'_>, RecoveryError> {
    let scope = TransactionScope::start(session).await;
    scope.map_err(|_| RecoveryError::Unavailable)
}

// formal: no decision — Resolve the attempt and name its commit for the domain.
pub async fn finish<T>(
    session: &mut ClientSession,
    result: Result<T, TransactionLogError>,
) -> Result<CommitOutcome<T>, RecoveryError> {
    resolve(session, result).await.map(outcome)
}

// formal: core — Give the caller its result only behind a resolved commit. | MongoDB driver | Abort before reporting a refused attempt. Repeat only the original commit, never its writes. | agent_capacity_recovery::commit_result::recovery_commit_result
pub async fn resolve<T>(
    session: &mut ClientSession,
    result: Result<T, TransactionLogError>,
) -> Result<RecoveryCommit<T>, RecoveryError> {
    let value = match result {
        Ok(value) => value,
        Err(failure) => {
            let _ = session.abort_guarded().await;
            return Err(error(failure));
        }
    };
    // Retry only the original commit, never its mutation. The shared helper
    // preserves an earlier Unknown even if a later response looks transient.
    let commit = recovery_commit_result(commit_transaction(session).await, value);
    if matches!(commit, RecoveryCommit::Unknown) {
        tracing::warn!("Capacity recovery commit unresolved; retain the original operation");
    }
    Ok(commit)
}

// formal: blocked — Give each resolved commit its name in the domain. | Layer 2 commit outcome | The verifier does not see the outcome; the test names every one. | recovery_transactions::every_commit_keeps_its_name
pub fn outcome<T>(commit: RecoveryCommit<T>) -> CommitOutcome<T> {
    match commit {
        RecoveryCommit::Recorded(recorded) => CommitOutcome::Recorded(recorded),
        RecoveryCommit::KnownAbort => CommitOutcome::KnownAbort,
        RecoveryCommit::Unknown => CommitOutcome::Unknown,
    }
}

// formal: blocked — Give each storage error its recovery error. | Layer 2 store and recovery errors | The verifier does not see either error; the test names every one. | recovery_transactions::every_storage_error_has_its_recovery_error
pub fn error(error: TransactionLogError) -> RecoveryError {
    match error {
        TransactionLogError::Domain(SandboxStoreError::AgentLimitReached { limit, live }) => {
            RecoveryError::WorkspaceCapacityFull { limit, live }
        }
        TransactionLogError::Domain(
            SandboxStoreError::Conflict | SandboxStoreError::SequenceConflict,
        ) => RecoveryError::Conflict,
        TransactionLogError::Domain(SandboxStoreError::Corrupt(_)) => {
            RecoveryError::InvalidEvidence
        }
        _ => RecoveryError::Unavailable,
    }
}
