//! Back off only between definitively aborted Agent publication transactions.
use cma_kit_mongo::retry::contention_delay;
use layer2_core::sandbox::store::{AgentWorkMutation, PreparedAgentOpenContext, SandboxStoreError};
use layer2_core::sandbox::Agent;
use sha2::{Digest, Sha256};

pub use rules::PublicationFailure;
use rules::RefusalSource;

pub mod rules;

// formal: no decision — Return the fixed label of this failure.
fn failure_label(failure: &PublicationFailure) -> &'static str {
    match failure {
        PublicationFailure::KnownAbortedCas => "known_aborted_cas",
        PublicationFailure::OwnerAuthorityRefused => "owner_authority_refused",
        PublicationFailure::WorkLeaseChanged => "work_lease_changed",
        PublicationFailure::UnknownCommit => "unknown_commit",
    }
}

// formal: blocked — Report one named failure without stored identities. | tracing subscriber and SHA-256 library | The line carries the fixed failure label and digests only. | publication_contention::boundary_lines_name_the_failure_without_identities
pub fn diagnose(mutation: &AgentWorkMutation, failure: PublicationFailure) {
    let failure = failure_label(&failure);
    tracing::info!(
        target: "agent_scheduler_failure",
        phase = "publication",
        failure,
        agent_status = mutation.agent.status.name(),
        operation_kind = ?mutation.agent.operation_lease().map(|lease| lease.op_kind),
        agent_sha256 = %format_args!("{:x}", Sha256::digest(mutation.agent.id.as_str().as_bytes())),
        "Agent publication boundary"
    );
}

// formal: core — Report a write conflict as a known abort. | MongoDB error types | Read the driver's error code. | agent_worker_transaction::contention::rules::write_conflict
pub fn diagnose_write_conflict(mutation: &AgentWorkMutation, error: &mongodb::error::Error) {
    if rules::write_conflict(driver_code(error)) {
        diagnose(mutation, PublicationFailure::KnownAbortedCas);
    }
}

// formal: blocked — Report the committed publication of a prepared Agent. | tracing subscriber and SHA-256 library | The line carries revisions and digests only. | publication_contention::boundary_lines_name_the_failure_without_identities
pub fn diagnose_prepared_commit(mutation: &AgentWorkMutation, observed: &PreparedAgentOpenContext) {
    let work_lease = format!("{}:{}", mutation.fence, mutation.holder);
    tracing::info!(
        target: "agent_scheduler_failure",
        phase = "prepared_commit",
        agent_sha256 = %format_args!("{:x}", Sha256::digest(mutation.agent.id.as_str().as_bytes())),
        work_lease_sha256 = %format_args!("{:x}", Sha256::digest(work_lease.as_bytes())),
        sandbox_revision = observed.sandbox.revision,
        workspace_revision = observed.workspace.revision,
        "Prepared Agent Ready publication committed"
    );
}

// formal: core — Report the refusal of the execution owner. | Layer 2 error type | Observe the conflict. | agent_worker_transaction::contention::rules::publication_refusal
pub fn diagnose_authority(mutation: &AgentWorkMutation, error: &SandboxStoreError) {
    let conflict = matches!(error, SandboxStoreError::Conflict);
    if let Some(failure) = rules::publication_refusal(conflict, RefusalSource::OwnerAuthority) {
        diagnose(mutation, failure);
    }
}

// formal: core — Report a refused validation only when the work lease changed. | Layer 2 Agent and error type | Observe the conflict and the current lease. | agent_worker_transaction::contention::rules::publication_refusal
pub fn diagnose_validation(
    current: &Agent,
    mutation: &AgentWorkMutation,
    error: &SandboxStoreError,
) {
    let source = RefusalSource::Validation {
        lease_held: current.work.owns(&mutation.holder, mutation.fence),
    };
    let conflict = matches!(error, SandboxStoreError::Conflict);
    if let Some(failure) = rules::publication_refusal(conflict, source) {
        diagnose(mutation, failure);
    }
}

/// Reuse the transaction's seed to de-synchronize writers that collided.
/// The seed adds at most 15 ms to the delay of each retry; attempt count and error semantics are unchanged.
// formal: core — Wait before every attempt except the first. | Tokio time | Sleep for the bounded delay of this attempt. | agent_worker_transaction::contention::rules::retry_waits
pub async fn backoff(attempt: usize, jitter: u64) {
    if rules::retry_waits(attempt) {
        tokio::time::sleep(contention_delay(attempt, jitter)).await;
    }
}

// formal: blocked — Report the spent retry budget and return the conflict. | tracing subscriber | The line carries the last driver code; the result is always the conflict. | publication_contention::boundary_lines_name_the_failure_without_identities
pub fn exhausted(
    mutation: &AgentWorkMutation,
    last: Option<&mongodb::error::Error>,
) -> SandboxStoreError {
    let code = last.and_then(driver_code);
    tracing::warn!(
        agent_id = %mutation.agent.id,
        authority_fence = mutation.fence,
        driver_code = code,
        "Agent publication contention exhausted the bounded retry budget"
    );
    // This exit is reachable only before commit or after Mongo explicitly
    // aborted the transaction. Unknown commits retain their reconciliation
    // path and must never acquire this retry/release classification.
    SandboxStoreError::Conflict
}

// formal: blocked — Read the code of a command or write error. | MongoDB error types | Only these two error kinds carry a server code. | publication_contention::boundary_lines_name_the_failure_without_identities
fn driver_code(error: &mongodb::error::Error) -> Option<i32> {
    match error.kind.as_ref() {
        mongodb::error::ErrorKind::Command(error) => Some(error.code),
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(error)) => {
            Some(error.code)
        }
        _ => None,
    }
}

// formal: core — Report the publication phase that met a write conflict. | MongoDB error types | Read the driver's error code. | agent_worker_transaction::contention::rules::write_conflict
pub fn diagnose_phase(
    mutation: &AgentWorkMutation,
    phase: &'static str,
    error: &mongodb::error::Error,
) {
    if rules::write_conflict(driver_code(error)) {
        tracing::warn!(agent_id = %mutation.agent.id, authority_fence = mutation.fence, phase,
            agent_status = mutation.agent.status.name(),
            operation_kind = ?mutation.agent.operation_lease().map(|lease| lease.op_kind),
            driver_code = 112,
            "Agent work publication write conflict");
    }
}

/// Diagnose slow publications without logging documents or driver error bodies.
pub struct PublicationTiming<'a> {
    mutation: &'a AgentWorkMutation,
    started: std::time::Instant,
    queue_ms: u64,
    attempts: usize,
    committed: bool,
}

impl<'a> PublicationTiming<'a> {
    // formal: blocked — Start the clock of one publication. | Rust monotonic clock | The clock supplies the start time. | publication_contention::only_repeated_or_slow_publications_wait_and_report
    pub fn new(mutation: &'a AgentWorkMutation) -> Self {
        Self {
            mutation,
            started: std::time::Instant::now(),
            queue_ms: 0,
            attempts: 0,
            committed: false,
        }
    }

    // formal: core — Record how long the publication waited for its permit. | Rust monotonic clock | Read the elapsed time. | agent_worker_transaction::contention::rules::elapsed_milliseconds
    pub fn acquired(&mut self) {
        self.queue_ms = rules::elapsed_milliseconds(self.started.elapsed().as_millis());
    }

    // formal: no decision — Count one transaction attempt.
    pub fn attempt(&mut self) {
        self.attempts += 1;
    }

    // formal: no decision — Record the confirmed commit.
    pub fn committed(&mut self) {
        self.committed = true;
    }
}

impl Drop for PublicationTiming<'_> {
    // formal: core — Report only a slow or repeated publication. | Clock | Read the elapsed time and the attempts. | agent_worker_transaction::contention::rules::publication_reported
    fn drop(&mut self) {
        let elapsed_ms = rules::elapsed_milliseconds(self.started.elapsed().as_millis());
        if rules::publication_reported(elapsed_ms, self.attempts) {
            tracing::info!(
                agent_id = %self.mutation.agent.id,
                agent_status = self.mutation.agent.status.name(),
                operation_kind = ?self.mutation.agent.operation_lease().map(|lease| lease.op_kind),
                authority_fence = self.mutation.fence,
                queue_ms = self.queue_ms,
                transaction_attempts = self.attempts,
                elapsed_ms,
                commit_confirmed = self.committed,
                "Agent work publication timing"
            );
        }
    }
}
