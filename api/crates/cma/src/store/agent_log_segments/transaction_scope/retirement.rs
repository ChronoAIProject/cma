use std::ops::ControlFlow;

use super::TransactionScope;
use crate::sandbox::native_retire::RetirementReceipt;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::store::native_retirement_action::{
    bulk_batch::RetirementWriteBatch, capture::retirement_inventory, plan_workspaces_and_worktrees,
    RetirementInventory,
};
use crate::store::outbox_debts::{Origin, UnbindTarget};
use crate::store::sandbox_maintenance::{
    reviewed_retirement::scoped::{
        prepare_reviewed_retirement, write_reviewed_retirement_receipt, ReviewEvidence,
        ReviewedRetirementResult,
    },
    transaction::ApplyError as MaintenanceError,
};
use crate::store::sandbox_transactions::{
    atomic_retire::{
        finish_seal, finish_seal_with_claim, prepare_seal, prepare_seal_with_claim, PendingSeal,
        PreparedSeal, RetirePrefetch,
    },
    ApplyError,
};
use crate::store::MongoSandboxStore;
use cma_core_store::operation_claims::folded_retirement::FoldedClaim;
use layer2_core::sandbox::reviewed_retirement::ReviewedRetirementMember;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxEventKind, Workspace};
use layer2_core::WorkspaceId;
use mongodb::bson::Document;

/// The parent, repository and reviewed writes of a retirement.
pub(in crate::store) trait RetirementScope {
    async fn check_operator_retirement(
        &mut self,
        store: &MongoSandboxStore,
        expected: &Sandbox,
    ) -> Result<(), ApplyError>;

    async fn prepare_retirement_seal(
        &mut self,
        store: &MongoSandboxStore,
        request: &RetireRequest<'_>,
        reject_retained_transition: bool,
    ) -> Result<ControlFlow<(RetirementOutcome, Sandbox), PendingSeal>, ApplyError>;

    async fn prepare_retirement_seal_with_claim(
        &mut self,
        store: &MongoSandboxStore,
        request: &RetireRequest<'_>,
        reject_retained_transition: bool,
        folded_claim: Option<&FoldedClaim<'_>>,
    ) -> Result<PreparedSeal, ApplyError>;

    async fn finish_retirement_seal(
        &mut self,
        store: &MongoSandboxStore,
        prepared: PendingSeal,
        inventory: RetirementInventory,
    ) -> Result<(RetirementOutcome, Sandbox), ApplyError>;

    async fn finish_retirement_seal_with_claim(
        &mut self,
        store: &MongoSandboxStore,
        prepared: PendingSeal,
        inventory: RetirementInventory,
        folded_claim: Option<&FoldedClaim<'_>>,
    ) -> Result<(RetirementOutcome, Sandbox, Option<Vec<u8>>), ApplyError>;

    async fn capture_retirement_inventory(
        &mut self,
        store: &MongoSandboxStore,
        previous: &Document,
        origin: &Origin,
        prefetch: Option<&mut RetirePrefetch>,
    ) -> Result<RetirementInventory, ApplyError>;

    async fn plan_retirement_workspaces(
        &mut self,
        store: &MongoSandboxStore,
        origin: &Origin,
        at: &str,
        lease: &Document,
        prefetched: Option<(Vec<Document>, Vec<Document>)>,
        batch: &mut RetirementWriteBatch,
    ) -> Result<Vec<WorkspaceId>, ApplyError>;

    async fn disable_retirement_triggers(
        &mut self,
        store: &MongoSandboxStore,
        origin: &Origin,
        prefetched_bindings: Option<Vec<Document>>,
    ) -> Result<Vec<UnbindTarget>, ApplyError>;

    async fn seal_operator_admission(
        &mut self,
        store: &MongoSandboxStore,
        target: &crate::sandbox::native_retire::RetireTarget<'_>,
        now_ms: i64,
    ) -> Result<RetirementOutcome, ApplyError>;

    async fn prepare_reviewed_retirement(
        &mut self,
        store: &MongoSandboxStore,
        evidence: ReviewEvidence<'_>,
    ) -> Result<ControlFlow<ReviewedRetirementResult, Sandbox>, MaintenanceError>;

    async fn write_reviewed_retirement_receipt(
        &mut self,
        store: &MongoSandboxStore,
        member: &ReviewedRetirementMember,
        sandbox: Sandbox,
        seal: RetirementReceipt,
    ) -> Result<ReviewedRetirementResult, MaintenanceError>;
}

impl RetirementScope for TransactionScope<'_> {
    async fn check_operator_retirement(
        &mut self,
        store: &MongoSandboxStore,
        expected: &Sandbox,
    ) -> Result<(), ApplyError> {
        store
            .check_operator_retirement(self.session(), expected)
            .await
    }

    async fn prepare_retirement_seal(
        &mut self,
        store: &MongoSandboxStore,
        request: &RetireRequest<'_>,
        reject_retained_transition: bool,
    ) -> Result<ControlFlow<(RetirementOutcome, Sandbox), PendingSeal>, ApplyError> {
        prepare_seal(store, self.session(), request, reject_retained_transition).await
    }

    async fn prepare_retirement_seal_with_claim(
        &mut self,
        store: &MongoSandboxStore,
        request: &RetireRequest<'_>,
        reject_retained_transition: bool,
        folded_claim: Option<&FoldedClaim<'_>>,
    ) -> Result<PreparedSeal, ApplyError> {
        prepare_seal_with_claim(
            store,
            self.session(),
            request,
            reject_retained_transition,
            folded_claim,
        )
        .await
    }

    async fn finish_retirement_seal(
        &mut self,
        store: &MongoSandboxStore,
        prepared: PendingSeal,
        inventory: RetirementInventory,
    ) -> Result<(RetirementOutcome, Sandbox), ApplyError> {
        finish_seal(store, self.session(), prepared, inventory).await
    }

    async fn finish_retirement_seal_with_claim(
        &mut self,
        store: &MongoSandboxStore,
        prepared: PendingSeal,
        inventory: RetirementInventory,
        folded_claim: Option<&FoldedClaim<'_>>,
    ) -> Result<(RetirementOutcome, Sandbox, Option<Vec<u8>>), ApplyError> {
        finish_seal_with_claim(store, self.session(), prepared, inventory, folded_claim).await
    }

    async fn capture_retirement_inventory(
        &mut self,
        store: &MongoSandboxStore,
        previous: &Document,
        origin: &Origin,
        prefetch: Option<&mut RetirePrefetch>,
    ) -> Result<RetirementInventory, ApplyError> {
        retirement_inventory(store, self.session(), previous, origin, prefetch).await
    }

    async fn plan_retirement_workspaces(
        &mut self,
        store: &MongoSandboxStore,
        origin: &Origin,
        at: &str,
        lease: &Document,
        prefetched: Option<(Vec<Document>, Vec<Document>)>,
        batch: &mut RetirementWriteBatch,
    ) -> Result<Vec<WorkspaceId>, ApplyError> {
        plan_workspaces_and_worktrees(store, self.session(), origin, at, lease, prefetched, batch)
            .await
    }

    async fn disable_retirement_triggers(
        &mut self,
        store: &MongoSandboxStore,
        origin: &Origin,
        prefetched_bindings: Option<Vec<Document>>,
    ) -> Result<Vec<UnbindTarget>, ApplyError> {
        crate::store::trigger_definitions::disable_owned_triggers(
            store,
            self.session(),
            &origin.sandbox_id,
            &origin.owner_id,
            prefetched_bindings,
        )
        .await
        .map_err(|error| match error.get_custom::<SandboxStoreError>() {
            Some(domain) => ApplyError::Domain(domain.clone()),
            None => ApplyError::Driver(error),
        })
    }

    async fn seal_operator_admission(
        &mut self,
        store: &MongoSandboxStore,
        target: &crate::sandbox::native_retire::RetireTarget<'_>,
        now_ms: i64,
    ) -> Result<RetirementOutcome, ApplyError> {
        use crate::store::sandbox_transactions::atomic_retire::operator_recovery::prepare;
        let pending = match prepare(store, self.session(), target, now_ms).await? {
            ControlFlow::Break(receipt) => return Ok(RetirementOutcome::Replayed(receipt)),
            ControlFlow::Continue(pending) => pending,
        };
        let member = store.agent_manager_instance().ok_or(ApplyError::Domain(
            SandboxStoreError::InvalidTransaction("retirement worker has no manager identity"),
        ))?;
        pending
            .finish(store, self, now_ms, member)
            .await
            .map(|(outcome, _)| outcome)
    }

    async fn prepare_reviewed_retirement(
        &mut self,
        store: &MongoSandboxStore,
        evidence: ReviewEvidence<'_>,
    ) -> Result<ControlFlow<ReviewedRetirementResult, Sandbox>, MaintenanceError> {
        prepare_reviewed_retirement(store, evidence, self.session()).await
    }

    async fn write_reviewed_retirement_receipt(
        &mut self,
        store: &MongoSandboxStore,
        member: &ReviewedRetirementMember,
        sandbox: Sandbox,
        seal: RetirementReceipt,
    ) -> Result<ReviewedRetirementResult, MaintenanceError> {
        write_reviewed_retirement_receipt(store, member, sandbox, seal, self.session()).await
    }
}
