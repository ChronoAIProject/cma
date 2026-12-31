//! The entry into a Sandbox retirement for its owner or an operator, with or
//! without the folded `operation_claims` row of `DELETE /api/v1/sandboxes/{id}`.

use std::future::Future;

use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{
    operator_retirement_operation_id, DirectRetireWithClaim, SandboxStoreError,
};
use layer2_core::sandbox::Sandbox;
use layer2_core::{DeterministicKeyTree, SandboxId, SubjectId};
use mongodb::{bson::DateTime, ClientSession};

use super::retirement_attempts::{RetirementAttemptError, RetirementTransactionStart};
use super::retirement_seal::{RetireRequest, RetirementOutcome};
use crate::operation_claims::folded_retirement::FoldedClaimOutcome;
use crate::CoreStore;

pub mod rules;
use rules::{
    claim_confirmation, claimed_admission, claimed_retirement, failed_attempts, ordinary_admission,
    retirement_account, retirement_source, wakes_cleanup, AttemptError, ClaimConfirmation,
    ClaimedAnswer, ClaimedEnd, RetirementAccount, RetirementSource, SealKind,
};

/// One attempt in a fresh transaction scope on the given session.
pub type AttemptFuture<'a, T> = BoxFuture<'a, Result<T, RetirementAttemptError>>;

/// What is stored after a commit with an unknown result.
pub type ReadbackFuture<T> = BoxFuture<'static, Result<T, SandboxStoreError>>;

pub type FoldedRetirement = FoldedClaimOutcome<RetirementOutcome>;

#[derive(Clone, Copy)]
pub struct SandboxRetirement<'a> {
    pub owner: &'a SubjectId,
    pub sandbox_id: &'a SandboxId,
    pub requested_at: &'a str,
    /// The instance that runs the cleanup, when this process has one.
    pub manager: Option<&'a str>,
}

/// The owned values of one retirement, the same for each attempt.
struct Prepared {
    owner: SubjectId,
    sandbox_id: SandboxId,
    op_id: String,
    member: String,
    now_ms: i64,
}

impl Prepared {
    // formal: blocked — Own the values that every attempt repeats. | Layer 2 identities | No choice here. | retirement_entry::an_operator_retires_only_the_sandbox_of_its_snapshot
    fn new(retirement: SandboxRetirement<'_>, op_id: String, member: &str, now_ms: i64) -> Self {
        Self {
            owner: retirement.owner.clone(),
            sandbox_id: retirement.sandbox_id.clone(),
            op_id,
            member: member.to_owned(),
            now_ms,
        }
    }

    // formal: no decision — Lend the owned values as the request of one attempt.
    fn request(&self) -> RetireRequest<'_> {
        RetireRequest {
            sandbox_id: &self.sandbox_id,
            owner: &self.owner,
            op_id: &self.op_id,
            member: &self.member,
            now_ms: self.now_ms,
        }
    }
}

// formal: core — Retire one Sandbox for its owner or an operator and return the confirmed row. | MongoDB driver and the caller's seal | The rule decides whether an attempt can start, before the snapshot is read. The operation, the attempts and the wake-up have their own rules. | sandbox_transactions::retirement_entry::rules::ordinary_admission
pub async fn retire_sandbox(
    core: &CoreStore,
    retirement: SandboxRetirement<'_>,
    operator_snapshot: Option<&Sandbox>,
    seal: impl for<'a> Fn(
        &'a mut ClientSession,
        &'a RetireRequest<'a>,
    ) -> AttemptFuture<'a, (RetirementOutcome, Sandbox)>,
    confirm: impl Fn(RetirementOutcome) -> ReadbackFuture<Option<(RetirementOutcome, Sandbox)>>,
    wake: impl FnOnce(&SandboxId, &RetirementOutcome),
) -> Result<Sandbox, SandboxStoreError> {
    let time = requested_ms(retirement.requested_at);
    let no_manager =
        SandboxStoreError::InvalidTransaction("owner retirement has no manager identity");
    let (now_ms, member) = ordinary_admission(time, retirement.manager, no_manager)?;
    let op_id = operation_id(retirement, operator_snapshot)?;
    let prepared = Prepared::new(retirement, op_id, member, now_ms);
    let (outcome, sandbox) = core
        .retirement_transaction_attempts(
            RetirementTransactionStart::CallerScope,
            async move |tx| seal(tx, &prepared.request()).await,
            async move |(outcome, _)| confirm(outcome).await,
        )
        .await?;
    wake_cleanup(retirement.sandbox_id, &outcome, wake);
    Ok(sandbox)
}

// formal: blocked — Read the acceptance time of the request. | BSON date text | No choice here. Any other text is refused. | retirement_entry::an_invalid_time_or_a_missing_manager_seals_nothing
fn requested_ms(requested_at: &str) -> Result<i64, SandboxStoreError> {
    DateTime::parse_rfc3339_str(requested_at)
        .map(|time| time.timestamp_millis())
        .map_err(|_| SandboxStoreError::InvalidTransaction("invalid retirement timestamp"))
}

// formal: core — Name the operation by the operator's snapshot or by the owner's request. | Layer 2 operation keys | The key texts have their own rules. | sandbox_transactions::retirement_entry::rules::retirement_source
fn operation_id(
    retirement: SandboxRetirement<'_>,
    snapshot: Option<&Sandbox>,
) -> Result<String, SandboxStoreError> {
    let (owner, sandbox) = (retirement.owner.as_str(), retirement.sandbox_id.as_str());
    let named = snapshot.map(|expected| (expected.owner.as_str(), expected.id.as_str()));
    match (retirement_source(named, owner, sandbox), snapshot) {
        (RetirementSource::Owner, _) => Ok(owner_operation_id(retirement)),
        (RetirementSource::Operator, Some(expected)) => {
            Ok(operator_retirement_operation_id(expected))
        }
        _ => Err(SandboxStoreError::Conflict),
    }
}

// formal: blocked — Name the owner's operation. It is the same for each request of this Sandbox. | Layer 2 operation keys | No choice here. | retirement_entry::an_operator_retires_only_the_sandbox_of_its_snapshot
fn owner_operation_id(retirement: SandboxRetirement<'_>) -> String {
    let (owner, sandbox) = (retirement.owner.as_str(), retirement.sandbox_id.as_str());
    DeterministicKeyTree::ingress_scope_key(owner, "retire_sandbox", sandbox)
}

// formal: core — Wake the cleanup of a sealed Sandbox. | The caller's wake-up | It runs once, after the confirmed commit. | sandbox_transactions::retirement_entry::rules::wakes_cleanup
fn wake_cleanup(
    sandbox_id: &SandboxId,
    outcome: &RetirementOutcome,
    wake: impl FnOnce(&SandboxId, &RetirementOutcome),
) {
    if wakes_cleanup(seal_kind(outcome)) {
        wake(sandbox_id, outcome);
    }
}

// formal: blocked — Name the kind of a seal without its receipt. | Layer 2 identities in the receipt | One word for each outcome. | retirement_entry::a_seal_wakes_the_cleanup_only_while_there_is_one
#[doc(hidden)]
pub fn seal_kind(outcome: &RetirementOutcome) -> SealKind {
    match outcome {
        RetirementOutcome::Sealed(_) => SealKind::Sealed,
        RetirementOutcome::Replayed(_) => SealKind::Replayed,
        RetirementOutcome::Retired { .. } => SealKind::Retired,
    }
}

// formal: core — Refuse an answer while the account is being erased or cannot be read. | The caller's account read | The rule names the state, and each state has one error. | sandbox_transactions::retirement_entry::rules::retirement_account
async fn require_open_account(
    account_erasing: impl Future<Output = Option<bool>>,
) -> Result<(), SandboxStoreError> {
    match retirement_account(account_erasing.await) {
        RetirementAccount::Open => Ok(()),
        RetirementAccount::Erasing => Err(SandboxStoreError::AccountDeletionInProgress),
        RetirementAccount::Unreadable => Err(SandboxStoreError::Unavailable(
            "account standing unavailable".into(),
        )),
    }
}

// formal: core — Keep a result whose commit is unknown only when its claim is stored. | The caller's claim read | Only a result that wrote a claim is read back. | sandbox_transactions::retirement_entry::rules::claim_confirmation
#[doc(hidden)]
pub async fn confirm_claimed(
    claim_stored: &impl Fn() -> ReadbackFuture<bool>,
    result: FoldedRetirement,
) -> Result<Option<FoldedRetirement>, SandboxStoreError> {
    let committed = matches!(result, FoldedClaimOutcome::Committed { .. });
    let mut confirmation = claim_confirmation(committed, None);
    if matches!(confirmation, ClaimConfirmation::Read) {
        let stored = claim_stored().await?;
        confirmation = claim_confirmation(committed, Some(stored));
    }
    Ok(matches!(confirmation, ClaimConfirmation::Keep).then_some(result))
}

// formal: core — Answer a retirement with a claim, after the account check where one is due. | The caller's account read and Layer 2 answers | The end of the attempts is read once. | sandbox_transactions::retirement_entry::rules::claimed_retirement
pub async fn retire_sandbox_with_claim(
    core: &CoreStore,
    retirement: SandboxRetirement<'_>,
    seal: impl for<'a> Fn(
        &'a mut ClientSession,
        &'a RetireRequest<'a>,
    ) -> AttemptFuture<'a, FoldedRetirement>,
    claim_stored: impl Fn() -> ReadbackFuture<bool>,
    account_erasing: impl Future<Output = Option<bool>>,
    wake: impl FnOnce(&SandboxId, &RetirementOutcome),
) -> Result<DirectRetireWithClaim, SandboxStoreError> {
    let end = claimed_end(core, retirement, seal, claim_stored).await;
    let step = claimed_retirement(end);
    if let Some(outcome) = &step.committed {
        wake_cleanup(retirement.sandbox_id, outcome, wake);
    }
    if step.check_account {
        require_open_account(account_erasing).await?;
    }
    claimed_answer(step.answer)
}

// formal: core — Run the attempts of a retirement with a claim to their end. | MongoDB driver and the caller's seal | The rule decides whether an attempt can start. The end of the attempts has its own rule. | sandbox_transactions::retirement_entry::rules::claimed_admission
async fn claimed_end(
    core: &CoreStore,
    retirement: SandboxRetirement<'_>,
    seal: impl for<'a> Fn(
        &'a mut ClientSession,
        &'a RetireRequest<'a>,
    ) -> AttemptFuture<'a, FoldedRetirement>,
    claim_stored: impl Fn() -> ReadbackFuture<bool>,
) -> ClaimedEnd<RetirementOutcome, Vec<u8>, SandboxStoreError> {
    let time = requested_ms(retirement.requested_at);
    let (now_ms, member) = match claimed_admission(time, retirement.manager) {
        Ok(start) => start,
        Err(end) => return end,
    };
    let op_id = owner_operation_id(retirement);
    let prepared = Prepared::new(retirement, op_id, member, now_ms);
    let ended = core
        .retirement_transaction_attempts(
            RetirementTransactionStart::CallerScope,
            async move |tx| seal(tx, &prepared.request()).await,
            async move |result| confirm_claimed(&claim_stored, result).await,
        )
        .await;
    attempts_end(ended)
}

// formal: blocked — Name the end of the attempts by its outcome, and leave an error to its own rule. | Domain outcomes | One word for each outcome. No choice here. | retirement_entry::each_end_of_the_attempts_keeps_its_place
#[doc(hidden)]
pub fn attempts_end(
    ended: Result<FoldedRetirement, SandboxStoreError>,
) -> ClaimedEnd<RetirementOutcome, Vec<u8>, SandboxStoreError> {
    match ended {
        Ok(FoldedClaimOutcome::Committed { outcome, encoded }) => {
            ClaimedEnd::Committed { outcome, encoded }
        }
        Ok(FoldedClaimOutcome::Replayed(encoded)) => ClaimedEnd::Replayed(encoded),
        Ok(FoldedClaimOutcome::FingerprintMismatch) => ClaimedEnd::FingerprintMismatch,
        Ok(FoldedClaimOutcome::Fallback) => ClaimedEnd::Fallback,
        Err(error) => failed_end(error),
    }
}

// formal: core — Choose what a failed attempt means for the answer. | Layer 2 store errors | The error itself is kept unless the ordinary path answers. | sandbox_transactions::retirement_entry::rules::failed_attempts
fn failed_end(
    error: SandboxStoreError,
) -> ClaimedEnd<RetirementOutcome, Vec<u8>, SandboxStoreError> {
    failed_attempts(attempt_error(&error), error)
}

// formal: blocked — Show the rule the store errors that it tells apart, with the unmodified text. | Layer 2 store errors | Every error is listed, so a new one does not compile before it has its place. | retirement_entry::every_store_error_keeps_its_place
#[doc(hidden)]
pub fn attempt_error(error: &SandboxStoreError) -> AttemptError {
    match error {
        SandboxStoreError::AccountDeletionInProgress => AttemptError::AccountDeletion,
        SandboxStoreError::NotFound => AttemptError::NotFound,
        SandboxStoreError::Conflict => AttemptError::Conflict,
        SandboxStoreError::LifecycleBusy { .. } => AttemptError::LifecycleBusy,
        SandboxStoreError::InvalidTransaction(text) => AttemptError::InvalidTransaction(text),
        SandboxStoreError::Budget(_)
        | SandboxStoreError::AdmissionPaused
        | SandboxStoreError::SessionCapacityUnavailable
        | SandboxStoreError::TransactionCleanupCapacityExhausted
        | SandboxStoreError::Duplicate
        | SandboxStoreError::AuthorityEnded
        | SandboxStoreError::CheckpointInProgress
        | SandboxStoreError::SequenceConflict
        | SandboxStoreError::CaptureAdvanced
        | SandboxStoreError::CommandOutputMismatch
        | SandboxStoreError::AgentLogCapacityExceeded
        | SandboxStoreError::LimitReached { .. }
        | SandboxStoreError::GlobalCapacityReached
        | SandboxStoreError::SandboxNotReady
        | SandboxStoreError::RetainedRuntimeUnverified
        | SandboxStoreError::WorkspaceRemovalSandboxPaused
        | SandboxStoreError::WorkspaceNameConflict
        | SandboxStoreError::WorkspaceLimitReached { .. }
        | SandboxStoreError::WorkspaceHasLiveAgents
        | SandboxStoreError::WorkspaceOriginConflict
        | SandboxStoreError::WorkspaceRecoveryConflict
        | SandboxStoreError::SandboxOriginConflict
        | SandboxStoreError::WorkspaceNotReady
        | SandboxStoreError::AgentLimitReached { .. }
        | SandboxStoreError::FirstMessageAttributionInvalid
        | SandboxStoreError::AgentCreationConflict
        | SandboxStoreError::InvalidPage
        | SandboxStoreError::Unavailable(_)
        | SandboxStoreError::AgentMessageUpdateUnpublished(_)
        | SandboxStoreError::Corrupt(_) => AttemptError::Other,
    }
}

// formal: blocked — Give the decided answer in the words of the store contract. | Layer 2 store contract | One word for each answer. | retirement_entry::a_claimed_retirement_checks_the_account_before_it_answers
fn claimed_answer(
    answer: ClaimedAnswer<Vec<u8>, SandboxStoreError>,
) -> Result<DirectRetireWithClaim, SandboxStoreError> {
    match answer {
        ClaimedAnswer::Completed(encoded) => Ok(DirectRetireWithClaim::Completed(encoded)),
        ClaimedAnswer::FingerprintMismatch => Ok(DirectRetireWithClaim::FingerprintMismatch),
        ClaimedAnswer::Fallback => Ok(DirectRetireWithClaim::Fallback),
        ClaimedAnswer::Error(error) => Err(error),
    }
}
