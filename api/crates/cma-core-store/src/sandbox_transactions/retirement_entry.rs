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
    fn new(retirement: SandboxRetirement<'_>, op_id: String, member: &str, now_ms: i64) -> Self {
        Self {
            owner: retirement.owner.clone(),
            sandbox_id: retirement.sandbox_id.clone(),
            op_id,
            member: member.to_owned(),
            now_ms,
        }
    }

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
    let now_ms = DateTime::parse_rfc3339_str(retirement.requested_at)
        .map_err(|_| SandboxStoreError::InvalidTransaction("invalid retirement timestamp"))?
        .timestamp_millis();
    let member = retirement
        .manager
        .ok_or(SandboxStoreError::InvalidTransaction(
            "owner retirement has no manager identity",
        ))?;
    let op_id = if let Some(expected) = operator_snapshot {
        if expected.owner != *retirement.owner || expected.id != *retirement.sandbox_id {
            return Err(SandboxStoreError::Conflict);
        }
        operator_retirement_operation_id(expected)
    } else {
        owner_operation_id(retirement)
    };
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

fn owner_operation_id(retirement: SandboxRetirement<'_>) -> String {
    let (owner, sandbox) = (retirement.owner.as_str(), retirement.sandbox_id.as_str());
    DeterministicKeyTree::ingress_scope_key(owner, "retire_sandbox", sandbox)
}

fn wake_cleanup(
    sandbox_id: &SandboxId,
    outcome: &RetirementOutcome,
    wake: impl FnOnce(&SandboxId, &RetirementOutcome),
) {
    if matches!(
        outcome,
        RetirementOutcome::Sealed(_) | RetirementOutcome::Replayed(_)
    ) {
        wake(sandbox_id, outcome);
    }
}

async fn require_open_account(
    account_erasing: impl Future<Output = Option<bool>>,
) -> Result<(), SandboxStoreError> {
    match account_erasing.await {
        Some(false) => Ok(()),
        Some(true) => Err(SandboxStoreError::AccountDeletionInProgress),
        None => Err(SandboxStoreError::Unavailable(
            "account standing unavailable".into(),
        )),
    }
}

async fn confirm_claimed(
    claim_stored: &impl Fn() -> ReadbackFuture<bool>,
    result: FoldedRetirement,
) -> Result<Option<FoldedRetirement>, SandboxStoreError> {
    if !matches!(result, FoldedClaimOutcome::Committed { .. }) {
        return Ok(Some(result));
    }
    Ok(claim_stored().await?.then_some(result))
}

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
    let now_ms = match DateTime::parse_rfc3339_str(retirement.requested_at) {
        Ok(timestamp) => timestamp.timestamp_millis(),
        Err(_) => {
            require_open_account(account_erasing).await?;
            return Err(SandboxStoreError::InvalidTransaction(
                "invalid retirement timestamp",
            ));
        }
    };
    let Some(member) = retirement.manager else {
        require_open_account(account_erasing).await?;
        return Ok(DirectRetireWithClaim::Fallback);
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
    let outcome = match ended {
        Ok(outcome) => outcome,
        Err(SandboxStoreError::AccountDeletionInProgress) => {
            return Err(SandboxStoreError::AccountDeletionInProgress);
        }
        Err(
            SandboxStoreError::NotFound
            | SandboxStoreError::Conflict
            | SandboxStoreError::LifecycleBusy { .. }
            | SandboxStoreError::InvalidTransaction("sandbox cannot transition to retirement"),
        ) => {
            require_open_account(account_erasing).await?;
            return Ok(DirectRetireWithClaim::Fallback);
        }
        Err(error) => {
            require_open_account(account_erasing).await?;
            return Err(error);
        }
    };
    match outcome {
        FoldedClaimOutcome::Committed { outcome, encoded } => {
            wake_cleanup(retirement.sandbox_id, &outcome, wake);
            Ok(DirectRetireWithClaim::Completed(encoded))
        }
        FoldedClaimOutcome::Replayed(encoded) => {
            require_open_account(account_erasing).await?;
            Ok(DirectRetireWithClaim::Completed(encoded))
        }
        FoldedClaimOutcome::FingerprintMismatch => {
            require_open_account(account_erasing).await?;
            Ok(DirectRetireWithClaim::FingerprintMismatch)
        }
        FoldedClaimOutcome::Fallback => {
            require_open_account(account_erasing).await?;
            Ok(DirectRetireWithClaim::Fallback)
        }
    }
}
