//! One accepted claim, one restricted attachment and one completion attempt.
use std::time::{Duration, SystemTime};

use layer2_core::sandbox::agent_capacity_recovery::{
    activation::RecoveryActivation,
    ports::{
        CapacityRecoveryRuntime, ClaimOutcome, CommitOutcome, CompletedAttachment, RecoveryError,
    },
    state::{RecoveryClaim, RecoveryConfirmation, RecoveryPhase, RecoveryRequest, RecoveryWork},
};

use super::{
    commit_result::RecoveryCommit,
    receipt_read::{recovery_receipt_request_matches, ReceiptRequest},
    records::result_phase,
    result_rules::RecoveryIdentity,
};

pub mod rules;
use rules::{
    activation_answer, attach_step, attaches_again, claim_matches, completed_revision,
    completion_step, ActivationAnswer, AttachStep, CompletionStep,
};

const CLAIM_TIME: Duration = Duration::from_secs(60);
// This timeout is shorter than the claim, including bounded store work.
const ATTACH_TIME: Duration = Duration::from_secs(15);
const RETRY_DELAY: Duration = Duration::from_secs(30);

/// Each operation obtains fresh current authority. The worker cannot turn a
/// discovery candidate or a prior authorization into permission to activate.
#[async_trait::async_trait]
pub trait AcceptedWork: Send + Sync {
    async fn claim(
        &self,
        request: &RecoveryRequest,
        holder: &str,
        now: &str,
        expires: &str,
    ) -> Result<ClaimOutcome, RecoveryError>;
    async fn complete(
        &self,
        claim: &RecoveryClaim,
        confirmation: &RecoveryConfirmation,
        now: &str,
    ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError>;
    async fn retry(
        &self,
        claim: &RecoveryClaim,
        now: &str,
        retry_at: &str,
    ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError>;
    async fn reconcile(
        &self,
        expected: &RecoveryWork,
    ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError>;
    async fn activation(
        &self,
        completed: &RecoveryWork,
    ) -> Result<RecoveryActivation, RecoveryError>;
    async fn require_activation(&self, completed: &RecoveryWork) -> Result<(), RecoveryError>;
}

// formal: blocked — Borrow the original request. | Rust String borrow | Each text is borrowed and the sequence is copied. | recovery_worker::foreign_request_time_refuses_before_attachment
pub fn request_values(request: &RecoveryRequest) -> ReceiptRequest<'_> {
    ReceiptRequest {
        identity: RecoveryIdentity {
            agent: request.agent_id.as_str(),
            key: &request.creation_key,
            fingerprint: &request.creation_fingerprint,
        },
        failure_sequence: request.failure_seq,
        requested_at: &request.requested_at,
    }
}

// formal: blocked — Borrow the outcome of one store commit. | Layer 2 commit outcome | Each outcome keeps its name and its work. | recovery_worker::uncertain_completion_reconciles_without_repeating_mutation_or_attachment
fn commit(outcome: &CommitOutcome<RecoveryWork>) -> RecoveryCommit<&RecoveryWork> {
    match outcome {
        CommitOutcome::Recorded(work) => RecoveryCommit::Recorded(work),
        CommitOutcome::KnownAbort => RecoveryCommit::KnownAbort,
        CommitOutcome::Unknown => RecoveryCommit::Unknown,
    }
}

// formal: core — Compute the exact work that a completion must record. | Layer 2 recovery work | Clone the claimed work, clear its lease and write the selected revision and the time. | agent_capacity_recovery::worker::rules::completed_revision
fn completed(claim: &RecoveryClaim, now: &str) -> Result<RecoveryWork, RecoveryError> {
    let mut work = claim.work.clone();
    work.phase = RecoveryPhase::Completed;
    work.revision = completed_revision(work.revision).ok_or(RecoveryError::InvalidEvidence)?;
    work.lease = None;
    work.completed_at = Some(now.to_owned());
    Ok(work)
}

// formal: blocked — Ask the runtime whether a new attachment carries a verified control. | Layer 2 runtime port | An attachment that was active before carries none, so its activation must be unchanged. | recovery_worker::only_a_new_attachment_can_carry_a_verified_control
pub fn control_evidence<R: CapacityRecoveryRuntime>(
    runtime: &R,
    attached: &CompletedAttachment<R::Attachment>,
) -> bool {
    match attached {
        CompletedAttachment::AlreadyActivated => false,
        CompletedAttachment::Reattached { attachment, .. } => {
            runtime.has_verified_control(attachment)
        }
    }
}

// formal: core — Attach completed work again under one activation. | Layer 2 runtime port and Tokio timer | Read the activation before and after the bounded attach; Layer 2 accepts the same one, or a later journal position under a verified control. Then confirm the attachment with the second reading and acknowledge it. | agent_capacity_recovery::worker::rules::activation_answer
async fn attach_completed<S: AcceptedWork, R: CapacityRecoveryRuntime>(
    store: &S,
    runtime: &R,
    work: &RecoveryWork,
) -> Result<(), RecoveryError> {
    let activation = store.activation(work).await?;
    let attached = tokio::time::timeout(ATTACH_TIME, runtime.reattach_completed(&activation))
        .await
        .map_err(|_| RecoveryError::Unavailable)??;
    let current = store.activation(work).await?;
    let verified = control_evidence(runtime, &attached);
    let attached = match activation_answer(&activation, &current, attached, |before, after| {
        before.accepts_readback(after, verified)
    }) {
        ActivationAnswer::Current(attached) => attached,
        ActivationAnswer::Changed => return Err(RecoveryError::Conflict),
    };
    if let CompletedAttachment::Reattached {
        attachment,
        confirmation,
    } = attached
    {
        current.require_confirmation(&confirmation)?;
        runtime.acknowledge(attachment, work).await?;
    }
    Ok(())
}

// formal: core — Run one accepted attempt: claim, attach, complete, then activate the exact recorded work. | Layer 2 store and runtime ports, Tokio timer | Await each port in this order; a timeout drops the attachment without input or acknowledgement. | agent_capacity_recovery::worker::rules::completion_step
pub async fn run<S: AcceptedWork, R: CapacityRecoveryRuntime>(
    store: &S,
    runtime: &R,
    request: &RecoveryRequest,
    holder: &str,
    at: SystemTime,
) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
    request.validate()?;
    let started = tokio::time::Instant::now();
    let now = layer2_core::rfc3339_at(at);
    let expires = layer2_core::rfc3339_at(at + CLAIM_TIME);
    let requested = request_values(request);
    let claim = match store.claim(request, holder, &now, &expires).await? {
        ClaimOutcome::Claimed(claim) => claim,
        ClaimOutcome::Waiting(work) | ClaimOutcome::Terminal(work) => {
            work.validate()?;
            if !recovery_receipt_request_matches(request_values(&work.request), requested) {
                return Err(RecoveryError::Conflict);
            }
            if attaches_again(result_phase(work.phase)) {
                attach_completed(store, runtime, &work).await?;
            }
            return Ok(CommitOutcome::Recorded(*work));
        }
        ClaimOutcome::Unknown => return Ok(CommitOutcome::Unknown),
    };
    claim.work.validate()?;
    let claimed = request_values(&claim.work.request);
    if !claim_matches(claimed, claim.agent.id.as_str(), requested) {
        return Err(RecoveryError::Conflict);
    }
    let answer = tokio::time::timeout(ATTACH_TIME, runtime.reattach_existing(&claim)).await;
    let step = attach_step(answer.ok(), |error| {
        matches!(error, RecoveryError::Unavailable)
    });
    let (attachment, confirmation) = match step {
        AttachStep::Confirm(attached) => attached,
        AttachStep::Fail(error) => return Err(error),
        AttachStep::Retry => {
            let now = at + started.elapsed();
            let retry_at = layer2_core::rfc3339_at(now + RETRY_DELAY);
            return store
                .retry(&claim, &layer2_core::rfc3339_at(now), &retry_at)
                .await;
        }
    };
    confirmation.validate_for(&claim)?;
    let now = layer2_core::rfc3339_at(at + started.elapsed());
    let expected = completed(&claim, &now)?;
    let mut outcome = store.complete(&claim, &confirmation, &now).await?;
    let mut reconciled = false;
    loop {
        match completion_step(commit(&outcome), reconciled, &expected, |a, b| a == b) {
            CompletionStep::Reconcile => {
                // Only an exact immutable receipt can settle this attempted result.
                // The completion mutation itself is never repeated here.
                outcome = store.reconcile(&expected).await?;
                reconciled = true;
            }
            CompletionStep::Activate => {
                store.require_activation(&expected).await?;
                runtime.acknowledge(attachment, &expected).await?;
                return Ok(outcome);
            }
            CompletionStep::Refuse => return Err(RecoveryError::InvalidEvidence),
            CompletionStep::Report => return Ok(outcome),
        }
    }
}
