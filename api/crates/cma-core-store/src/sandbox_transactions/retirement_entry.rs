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
    claim_confirmation, claimed_retirement, retirement_account, retirement_source, wakes_cleanup,
    ClaimConfirmation, ClaimedAnswer, ClaimedEnd, RetirementAccount, RetirementSource, SealKind,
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

// formal: blocked — Retire one Sandbox for its owner or an operator and return the confirmed row. | MongoDB driver and the caller's seal | No choice here. The operation, the attempts and the wake-up are decided by their own rules. | retirement_entry::a_seal_wakes_the_cleanup_only_while_there_is_one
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
    let now_ms = requested_ms(retirement.requested_at)?;
    let member = retirement
        .manager
        .ok_or(SandboxStoreError::InvalidTransaction(
            "owner retirement has no manager identity",
        ))?;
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
fn seal_kind(outcome: &RetirementOutcome) -> SealKind {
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

// formal: blocked — Run the attempts of a retirement with a claim to their end. | MongoDB driver and the caller's seal | No choice here. A request without a valid time or a manager ends before the first attempt. | retirement_entry::an_invalid_time_or_a_missing_manager_seals_nothing
async fn claimed_end(
    core: &CoreStore,
    retirement: SandboxRetirement<'_>,
    seal: impl for<'a> Fn(
        &'a mut ClientSession,
        &'a RetireRequest<'a>,
    ) -> AttemptFuture<'a, FoldedRetirement>,
    claim_stored: impl Fn() -> ReadbackFuture<bool>,
) -> ClaimedEnd<RetirementOutcome, Vec<u8>, SandboxStoreError> {
    let now_ms = match requested_ms(retirement.requested_at) {
        Ok(now_ms) => now_ms,
        Err(error) => return ClaimedEnd::InvalidTime(error),
    };
    let Some(member) = retirement.manager else {
        return ClaimedEnd::NoManager;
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

// formal: blocked — Name the end of the attempts by its outcome or its error. | Layer 2 store errors | Not found, conflict, busy lifecycle and the refused transition are one kind. | retirement_entry::each_end_of_the_attempts_keeps_its_place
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
        Err(error @ SandboxStoreError::AccountDeletionInProgress) => ClaimedEnd::Erasing(error),
        Err(
            SandboxStoreError::NotFound
            | SandboxStoreError::Conflict
            | SandboxStoreError::LifecycleBusy { .. }
            | SandboxStoreError::InvalidTransaction("sandbox cannot transition to retirement"),
        ) => ClaimedEnd::Refused,
        Err(error) => ClaimedEnd::Failed(error),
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
