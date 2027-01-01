//! The steps of a repository retirement that belong to other owners of this store.

use cma_core_store::sandbox_transactions::repository_failure::{
    bootstrap_unavailable, BootstrapCalls, BootstrapLease, RepositoryFailureCalls,
    SealReadbackCalls, TaskOperation,
};
use layer1_public::rest::creation_outcomes::RefusalCode;
use layer1_public::rest::AgentLifecycleProvisioningError;
use layer2_core::sandbox::reviewed_retirement::ReviewedRetirementReceipt;
use layer2_core::sandbox::Sandbox;
use layer2_core::{StoreError, SubjectId};
use mongodb::bson::{doc, Document};

use super::*;
use crate::store::agent_lifecycle_operations::{LifecycleRecord, COLLECTION};
use crate::store::creation_outcomes::publication::{
    failure_update, live_claim, transition_claimed_outcome,
};
use crate::store::LifecycleLease;

pub(super) fn failure_calls() -> RepositoryFailureCalls<MongoSandboxStore, LifecycleRecord> {
    RepositoryFailureCalls {
        operation: task_operation,
        claim: LifecycleRecord::claim_snapshot_filter,
        read_sandbox,
        read_agent,
        member: |store| store.agent_manager_instance.as_deref(),
        seal: |store, scope, request| {
            Box::pin(atomic_retire::seal_in_transaction(store, scope, request))
        },
    }
}

fn task_operation(operation: &LifecycleRecord) -> TaskOperation<'_> {
    let input = &operation.input;
    TaskOperation {
        id: &operation.id,
        owner: &operation.owner,
        sandbox_id: operation.sandbox_id.as_deref(),
        agent_id: operation.agent_id.as_deref(),
        behavior: input.behavior,
        names_sandbox: input.request.sandbox_id.is_some(),
        names_workspace: input.request.workspace_id.is_some(),
        repository: input
            .request
            .repository
            .as_ref()
            .map(|repository| (repository.url.as_str(), repository.reference.as_deref())),
        message: input.request.initial_message.as_deref(),
        setup_message: input.setup_message.as_deref(),
        public: operation.public_repository.as_ref(),
        connected: operation.repository_access_pin.as_ref(),
        commit: operation.repository_commit.as_deref(),
    }
}

fn bootstrap_calls() -> BootstrapCalls<MongoSandboxStore, LifecycleRecord> {
    BootstrapCalls {
        failure: failure_calls(),
        live_claim: |lease| live_claim(lease.id, lease.token),
        diagnostic: crate::agent_lifecycle::preparation_diagnostic,
        publish: |store, session, failure| {
            Box::pin(async move {
                let lease = failure.lease;
                let diagnostic = failure.diagnostic.map(|detail| {
                    AgentLifecycleProvisioningError::Conflict(detail.into()).to_string()
                });
                let update = failure_update(
                    lease.id,
                    diagnostic.as_deref().unwrap_or(lease.error),
                    None,
                    RefusalCode::CreationFailed,
                )?;
                let operations = store
                    .client
                    .database(&store.sandboxes.namespace().db)
                    .collection::<Document>(COLLECTION);
                transition_claimed_outcome(
                    &operations,
                    session,
                    lease.id,
                    lease.token,
                    doc! {"owner": lease.owner.as_str(), "sandbox_id": failure.sandbox_id.as_str()},
                    update,
                )
                .await
                .map_err(bootstrap_unavailable)
            })
        },
        notify: MongoSandboxStore::notify_sandbox_admitted,
    }
}

fn readback_calls() -> SealReadbackCalls<MongoSandboxStore> {
    SealReadbackCalls {
        read: |store, filter| {
            Box::pin(store.read_retirement_receipt("retirement seal commit", filter))
        },
        read_seal,
        read_review: MongoSandboxStore::decode_reviewed_retirement_receipt,
    }
}

pub(super) fn read_seal(row: &Document) -> Result<(Sandbox, RetirementReceipt), SandboxStoreError> {
    atomic_retire::Seal::read_snapshot(row).map(|(sandbox, _, seal)| (sandbox, seal.receipt))
}

impl MongoSandboxStore {
    pub(crate) async fn retire_failed_bootstrap(
        &self,
        owner: &SubjectId,
        lease: &LifecycleLease,
        error: &str,
    ) -> Result<bool, StoreError> {
        let lease = BootstrapLease {
            id: &lease.id,
            token: &lease.token,
            owner,
            error,
        };
        self.core()
            .retire_failed_bootstrap(self, lease, &bootstrap_calls())
            .await
    }

    pub(crate) async fn confirm_retirement_seal(
        &self,
        outcome: RetirementOutcome,
        reviewed: Option<&ReviewedRetirementReceipt>,
    ) -> Result<Option<RetirementOutcome>, SandboxStoreError> {
        self.core()
            .confirm_retirement_seal(self, outcome, reviewed, &readback_calls())
            .await
            .map(|row| row.map(|(outcome, _)| outcome))
    }

    pub(crate) async fn confirm_retirement_seal_with_sandbox(
        &self,
        outcome: RetirementOutcome,
    ) -> Result<Option<(RetirementOutcome, Sandbox)>, SandboxStoreError> {
        self.core()
            .confirm_retirement_seal(self, outcome, None, &readback_calls())
            .await
    }
}
