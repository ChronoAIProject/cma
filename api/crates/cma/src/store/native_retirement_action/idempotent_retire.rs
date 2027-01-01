//! The callers of the retirement entry in Core Store. They open the transaction scope and seal.

use std::sync::Arc;

use cma_core_store::operation_claims::folded_retirement::FoldedClaim;
use cma_core_store::sandbox_transactions::retirement_attempts::AttemptFuture;
use cma_core_store::sandbox_transactions::retirement_entry::{
    retire_sandbox, retire_sandbox_with_claim, FoldedRetirement, SandboxRetirement,
};
use layer2_core::sandbox::store::{DirectRetireWithClaim, RetireOutcomeEncoder, SandboxStoreError};
use layer2_core::sandbox::Sandbox;
use layer2_core::{OperationClaim, SandboxId, SubjectId};
use mongodb::ClientSession;

use super::transaction::RetirementAttemptError;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::store::account_deletions::MongoAccountDeletionStore;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore};
use crate::store::sandbox_transactions::atomic_retire::{
    seal_in_transaction_with_claim, seal_in_transaction_with_sandbox,
};

fn seal<'a>(
    store: MongoSandboxStore,
    session: &'a mut ClientSession,
    request: &'a RetireRequest<'a>,
    reject_retained_transition: bool,
    operator_snapshot: Option<Arc<Sandbox>>,
) -> AttemptFuture<'a, (RetirementOutcome, Sandbox)> {
    Box::pin(async move {
        let mut scope = TransactionScope::start_retirement(session)
            .await
            .map_err(RetirementAttemptError::Start)?;
        if let Some(expected) = operator_snapshot.as_deref() {
            let core = store.core();
            core.check_operator_retirement(&store, scope.session(), expected)
                .await
                .map_err(RetirementAttemptError::Body)?;
        }
        seal_in_transaction_with_sandbox(&store, &mut scope, request, reject_retained_transition)
            .await
            .map_err(RetirementAttemptError::Body)
    })
}

fn seal_with_claim<'a>(
    store: MongoSandboxStore,
    session: &'a mut ClientSession,
    request: &'a RetireRequest<'a>,
    claim: OperationClaim,
    encode_outcome: Arc<RetireOutcomeEncoder>,
) -> AttemptFuture<'a, FoldedRetirement> {
    Box::pin(async move {
        let mut scope = TransactionScope::start_retirement(session)
            .await
            .map_err(RetirementAttemptError::Start)?;
        let folded = FoldedClaim {
            claim: &claim,
            encode_outcome: encode_outcome.as_ref(),
        };
        seal_in_transaction_with_claim(&store, &mut scope, request, true, folded)
            .await
            .map_err(RetirementAttemptError::Body)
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
        let (write_store, verify_store) = (self.clone(), self.clone());
        let expected = operator_snapshot.cloned().map(Arc::new);
        let retirement = SandboxRetirement {
            owner,
            sandbox_id,
            requested_at,
            manager: self.agent_manager_instance(),
        };
        retire_sandbox(
            self.core(),
            retirement,
            operator_snapshot,
            move |session, request| {
                let (store, expected) = (write_store.clone(), expected.clone());
                seal(
                    store,
                    session,
                    request,
                    reject_retained_transition,
                    expected,
                )
            },
            move |outcome| {
                let store = verify_store.clone();
                Box::pin(async move { store.confirm_retirement_seal_with_sandbox(outcome).await })
            },
            |sandbox_id, outcome| {
                wake(sandbox_id, outcome);
                self.notify_outbox_committed(sandbox_id);
            },
        )
        .await
    }

    /// Nothing when the account cannot be read.
    async fn owner_account_erasing(&self, owner: &SubjectId) -> Option<bool> {
        let database = self.client.database(&self.sandboxes.namespace().db);
        let accounts = MongoAccountDeletionStore::from_database(&database);
        accounts.erasing(owner).await.ok()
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
        let (write_store, verify_store) = (self.clone(), self.clone());
        let (write_claim, verify_claim) = (claim.clone(), claim.clone());
        let retirement = SandboxRetirement {
            owner,
            sandbox_id,
            requested_at,
            manager: self.agent_manager_instance(),
        };
        retire_sandbox_with_claim(
            self.core(),
            retirement,
            move |session, request| {
                let (store, claim) = (write_store.clone(), write_claim.clone());
                seal_with_claim(store, session, request, claim, encode_outcome.clone())
            },
            move || {
                let stored = verify_store.core().committed_claim_reader(&verify_claim);
                Box::pin(async move {
                    wait_for_reconciliation("folded retirement claim commit", stored)
                        .await
                        .map_err(SandboxStoreError::Unavailable)?
                })
            },
            self.owner_account_erasing(owner),
            |sandbox_id, outcome| {
                wake(sandbox_id, outcome);
                self.notify_outbox_committed(sandbox_id);
            },
        )
        .await
    }
}
