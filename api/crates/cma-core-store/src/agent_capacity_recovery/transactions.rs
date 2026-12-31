//! One accepted-work attempt per exclusive transaction. An uncertain commit
//! never repeats the mutation or authorizes a runtime attachment/acknowledgement.
use super::commit_result::{recovery_commit_result, RecoveryCommit};
use crate::{
    agent_log_segments::TransactionLogError,
    transaction_terminal::{guarded::GuardedTerminal as _, publication::commit_transaction},
};
use layer2_core::sandbox::{
    agent_capacity_recovery::ports::{CommitOutcome, RecoveryError},
    store::SandboxStoreError,
};
use mongodb::ClientSession;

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
