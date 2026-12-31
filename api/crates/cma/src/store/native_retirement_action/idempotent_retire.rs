//! Folded `operation_claims` retirement entry point for `DELETE /api/v1/sandboxes/{id}`.

use std::sync::Arc;

use cma_core_store::operation_claims::folded_retirement::{FoldedClaim, FoldedClaimOutcome};
use layer2_core::sandbox::store::{DirectRetireWithClaim, RetireOutcomeEncoder, SandboxStoreError};
use layer2_core::sandbox::Sandbox;
use layer2_core::{DeterministicKeyTree, OperationClaim, SandboxId, SubjectId};

use super::transaction::{RetirementAttemptError, RetirementTransactionStart};
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::store::agent_log_segments::transaction_scope::{RetirementScope, TransactionScope};
use crate::store::sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore};
use crate::store::sandbox_transactions::atomic_retire::{
    seal_in_transaction_with_claim, seal_in_transaction_with_sandbox,
};
use crate::store::sandbox_transactions::ApplyError;

type FoldedRetirement = FoldedClaimOutcome<RetirementOutcome>;

fn seal_in_transaction_with_sandbox_boxed<'a, 's>(
    store: &'a MongoSandboxStore,
    scope: &'a mut TransactionScope<'s>,
    request: &'a RetireRequest<'a>,
    reject_retained_transition: bool,
    operator_snapshot: Option<&'a Sandbox>,
) -> futures_util::future::BoxFuture<'a, Result<(RetirementOutcome, Sandbox), ApplyError>> {
    Box::pin(async move {
        if let Some(expected) = operator_snapshot {
            scope.check_operator_retirement(store, expected).await?;
        }
        seal_in_transaction_with_sandbox(store, scope, request, reject_retained_transition).await
    })
}

struct ClaimAttemptParams {
    store: MongoSandboxStore,
    sandbox_id: SandboxId,
    owner: SubjectId,
    op_id: String,
    member: String,
    now_ms: i64,
    claim: OperationClaim,
    encode_outcome: Arc<RetireOutcomeEncoder>,
}

fn run_retire_with_claim_attempt_boxed<'a>(
    params: &'a ClaimAttemptParams,
    tx: &'a mut mongodb::ClientSession,
) -> futures_util::future::BoxFuture<'a, Result<FoldedRetirement, RetirementAttemptError>> {
    Box::pin(async move {
        let request = RetireRequest {
            sandbox_id: &params.sandbox_id,
            owner: &params.owner,
            op_id: &params.op_id,
            member: &params.member,
            now_ms: params.now_ms,
        };
        let mut scope = TransactionScope::start_retirement(tx)
            .await
            .map_err(RetirementAttemptError::Start)?;
        let folded = FoldedClaim {
            claim: &params.claim,
            encode_outcome: params.encode_outcome.as_ref(),
        };
        seal_in_transaction_with_claim(&params.store, &mut scope, &request, true, folded)
            .await
            .map_err(RetirementAttemptError::Body)
    })
}

fn confirm_folded_claim_commit_boxed(
    store: MongoSandboxStore,
    claim: OperationClaim,
    result: FoldedRetirement,
) -> futures_util::future::BoxFuture<'static, Result<Option<FoldedRetirement>, SandboxStoreError>> {
    Box::pin(async move {
        if !matches!(result, FoldedClaimOutcome::Committed { .. }) {
            return Ok(Some(result));
        }
        let confirmed = wait_for_reconciliation(
            "folded retirement claim commit",
            store.core().committed_claim_reader(&claim),
        )
        .await
        .map_err(SandboxStoreError::Unavailable)??;
        Ok(confirmed.then_some(result))
    })
}

impl MongoSandboxStore {
    pub(crate) async fn retire_owner_sandbox(
        &self,
        sandbox: &Sandbox,
        requested_at: &str,
        wake: impl FnOnce(&SandboxId, &RetirementOutcome),
    ) -> Result<Sandbox, SandboxStoreError> {
        self.retire_owner_sandbox_by_id(&sandbox.owner, &sandbox.id, requested_at, false, wake)
            .await
    }

    pub(crate) async fn retire_owner_sandbox_by_id(
        &self,
        owner: &SubjectId,
        sandbox_id: &SandboxId,
        requested_at: &str,
        reject_retained_transition: bool,
        wake: impl FnOnce(&SandboxId, &RetirementOutcome),
    ) -> Result<Sandbox, SandboxStoreError> {
        self.retire_sandbox_by_id(
            owner,
            sandbox_id,
            requested_at,
            reject_retained_transition,
            None,
            wake,
        )
        .await
    }

    pub(in crate::store) async fn retire_sandbox_by_id(
        &self,
        owner: &SubjectId,
        sandbox_id: &SandboxId,
        requested_at: &str,
        reject_retained_transition: bool,
        operator_snapshot: Option<&Sandbox>,
        wake: impl FnOnce(&SandboxId, &RetirementOutcome),
    ) -> Result<Sandbox, SandboxStoreError> {
        let now_ms = mongodb::bson::DateTime::parse_rfc3339_str(requested_at)
            .map_err(|_| SandboxStoreError::InvalidTransaction("invalid retirement timestamp"))?
            .timestamp_millis();
        let member = self
            .agent_manager_instance()
            .ok_or(SandboxStoreError::InvalidTransaction(
                "owner retirement has no manager identity",
            ))?;
        let op_id = if let Some(expected) = operator_snapshot {
            if expected.owner != *owner || expected.id != *sandbox_id {
                return Err(SandboxStoreError::Conflict);
            }
            layer2_core::sandbox::store::operator_retirement_operation_id(expected)
        } else {
            DeterministicKeyTree::ingress_scope_key(
                owner.as_str(),
                "retire_sandbox",
                sandbox_id.as_str(),
            )
        };
        let write_store = self.clone();
        let verify_store = self.clone();
        let tx_sandbox_id = sandbox_id.clone();
        let tx_owner = owner.clone();
        let tx_op_id = op_id;
        let tx_member = member.to_owned();
        let tx_operator_snapshot = operator_snapshot.cloned();
        let (outcome, sandbox) = self
            .core()
            .retirement_transaction_attempts(
                RetirementTransactionStart::CallerScope,
                async move |tx| {
                    let request = RetireRequest {
                        sandbox_id: &tx_sandbox_id,
                        owner: &tx_owner,
                        op_id: &tx_op_id,
                        member: &tx_member,
                        now_ms,
                    };
                    let mut scope = TransactionScope::start_retirement(tx)
                        .await
                        .map_err(RetirementAttemptError::Start)?;
                    seal_in_transaction_with_sandbox_boxed(
                        &write_store,
                        &mut scope,
                        &request,
                        reject_retained_transition,
                        tx_operator_snapshot.as_ref(),
                    )
                    .await
                    .map_err(RetirementAttemptError::Body)
                },
                async move |(outcome, _)| {
                    verify_store
                        .confirm_retirement_seal_with_sandbox(outcome)
                        .await
                },
            )
            .await?;
        if matches!(
            outcome,
            RetirementOutcome::Sealed(_) | RetirementOutcome::Replayed(_)
        ) {
            wake(sandbox_id, &outcome);
            self.notify_outbox_committed(sandbox_id);
        }
        Ok(sandbox)
    }

    async fn require_account_not_erasing(
        &self,
        owner: &SubjectId,
    ) -> Result<(), SandboxStoreError> {
        let database = self.client.database(&self.sandboxes.namespace().db);
        let erasing =
            crate::store::account_deletions::MongoAccountDeletionStore::from_database(&database)
                .erasing(owner)
                .await
                .map_err(|_| {
                    SandboxStoreError::Unavailable("account standing unavailable".into())
                })?;
        if erasing {
            return Err(SandboxStoreError::AccountDeletionInProgress);
        }
        Ok(())
    }

    pub(crate) async fn retire_owner_sandbox_with_claim(
        &self,
        owner: &SubjectId,
        sandbox_id: &SandboxId,
        requested_at: &str,
        claim: &OperationClaim,
        encode_outcome: Arc<RetireOutcomeEncoder>,
        wake: impl FnOnce(&SandboxId, &RetirementOutcome),
    ) -> Result<DirectRetireWithClaim, SandboxStoreError> {
        let now_ms = match mongodb::bson::DateTime::parse_rfc3339_str(requested_at) {
            Ok(timestamp) => timestamp.timestamp_millis(),
            Err(_) => {
                self.require_account_not_erasing(owner).await?;
                return Err(SandboxStoreError::InvalidTransaction(
                    "invalid retirement timestamp",
                ));
            }
        };
        let Some(member) = self.agent_manager_instance() else {
            self.require_account_not_erasing(owner).await?;
            return Ok(DirectRetireWithClaim::Fallback);
        };
        let op_id = DeterministicKeyTree::ingress_scope_key(
            owner.as_str(),
            "retire_sandbox",
            sandbox_id.as_str(),
        );
        let params = ClaimAttemptParams {
            store: self.clone(),
            sandbox_id: sandbox_id.clone(),
            owner: owner.clone(),
            op_id,
            member: member.to_owned(),
            now_ms,
            claim: claim.clone(),
            encode_outcome,
        };
        let verify_store = self.clone();
        let confirm_claim = claim.clone();

        let outcome = match self
            .core()
            .retirement_transaction_attempts(
                RetirementTransactionStart::CallerScope,
                async move |tx| run_retire_with_claim_attempt_boxed(&params, tx).await,
                async move |result| {
                    confirm_folded_claim_commit_boxed(
                        verify_store.clone(),
                        confirm_claim.clone(),
                        result,
                    )
                    .await
                },
            )
            .await
        {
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
                self.require_account_not_erasing(owner).await?;
                return Ok(DirectRetireWithClaim::Fallback);
            }
            Err(error) => {
                self.require_account_not_erasing(owner).await?;
                return Err(error);
            }
        };

        match outcome {
            FoldedClaimOutcome::Committed { outcome, encoded } => {
                if matches!(
                    outcome,
                    RetirementOutcome::Sealed(_) | RetirementOutcome::Replayed(_)
                ) {
                    wake(sandbox_id, &outcome);
                    self.notify_outbox_committed(sandbox_id);
                }
                Ok(DirectRetireWithClaim::Completed(encoded))
            }
            FoldedClaimOutcome::Replayed(encoded) => {
                self.require_account_not_erasing(owner).await?;
                Ok(DirectRetireWithClaim::Completed(encoded))
            }
            FoldedClaimOutcome::FingerprintMismatch => {
                self.require_account_not_erasing(owner).await?;
                Ok(DirectRetireWithClaim::FingerprintMismatch)
            }
            FoldedClaimOutcome::Fallback => {
                self.require_account_not_erasing(owner).await?;
                Ok(DirectRetireWithClaim::Fallback)
            }
        }
    }
}
