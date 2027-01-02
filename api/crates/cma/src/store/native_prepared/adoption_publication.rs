//! Commits receipt-qualified parent and child readiness together.
use super::unavailable;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker::native_create::{ColdCreateReceipt, PreparedCreateReceipt};
use crate::store::sandbox_admission::atomic_create::create_publication_at;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::MongoSandboxCredentialStore;
use cma_operation_runner::fenced_timeout::prepared_create_store_rules::prepared_publication_receipt_matches;
use cma_operation_runner::fenced_timeout::provision_publication_preparation::{
    provision_publication_preparation, ColdPublicationObservation, ColdPublicationPreparation,
};
use cma_operation_runner::fenced_timeout::provision_store_rules::cold_publication_receipt_matches;
use layer2_core::sandbox::store::AgentAdmission;
use layer2_core::sandbox::{SandboxStoreError, Workspace};

#[path = "adoption_children.rs"]
mod children;
#[path = "adoption_publication/commit.rs"]
mod commit;
#[path = "adoption_publication/pinned_agents.rs"]
mod pinned_agents;
#[path = "adoption_publication/publication_session.rs"]
mod publication_session;
#[path = "adoption_settlement.rs"]
mod settlement;

impl MongoSandboxStore {
    // formal: blocked — Check the bootstrap receipt before reading publication time and invoking the existing Workspace, roster and session writers. | Async MongoDB read and transaction | cold_publication_receipt_matches guards the receipt. provision_publication_preparation preserves time, Workspace and roster order and the first refusal. | sandbox::worker_tests::execution_tests::b2_mongo_contracts::cold_bootstrap_replays_one_claim_one_mint_one_install
    pub(crate) async fn commit_cold_create(
        &self,
        ctx: &OperationContext,
        custody: &MongoSandboxCredentialStore,
        receipt: ColdCreateReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let original_key = ctx.keys().supervisor_operation_key("bootstrap");
        if !cold_publication_receipt_matches(
            ctx.lease.op_kind,
            ctx.lease.op_fence,
            original_key.as_str(),
            receipt.bootstrap.authority_fence,
            &receipt.bootstrap.receipt.rt_op_id,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        use ColdPublicationObservation as Observation;
        use ColdPublicationPreparation as Action;

        let mut observed = Observation::Time(create_publication_at(self, ctx, at).await);
        loop {
            observed = match provision_publication_preparation(observed) {
                Action::BuildWorkspace(at) => {
                    let workspace = receipt.ready_workspace(&at);
                    Observation::Workspace(at, workspace)
                }
                Action::BuildRoster(at, workspace) => {
                    let pinned =
                        pinned_agents::admissions(receipt.pinned_agents.as_ref(), &workspace, &at);
                    Observation::Roster(at, workspace, pinned)
                }
                Action::Commit(at, workspace, pinned) => {
                    return self
                        .commit_create_success(
                            ctx,
                            custody,
                            &receipt.parent,
                            &receipt.credential,
                            CreateSuccessLineage::Cold(&workspace, &receipt.bootstrap, &pinned),
                            &at,
                        )
                        .await;
                }
                Action::Refuse(error) => return Err(error),
            };
        }
    }

    // formal: blocked — The receipt rule chooses whether to read the publication time and enter the existing session writer. | Async MongoDB read and transaction | fenced_timeout::prepared_create_store_rules::prepared_publication_receipt_matches | prepared_publication_refuses_unbound_receipts_before_database_access
    pub(crate) async fn commit_prepared_create(
        &self,
        ctx: &OperationContext,
        custody: &MongoSandboxCredentialStore,
        receipt: PreparedCreateReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let original_key = ctx
            .keys()
            .supervisor_operation_key("prepare_agent_resources");
        if !prepared_publication_receipt_matches(
            ctx.lease.op_kind,
            ctx.lease.op_fence,
            original_key.as_str(),
            receipt.resources.authority_fence,
            &receipt.resources.receipt.rt_op_id,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let committed_at = create_publication_at(self, ctx, at).await?;
        self.commit_create_success(
            ctx,
            custody,
            &receipt.parent,
            &receipt.credential,
            CreateSuccessLineage::Prepared(&receipt),
            &committed_at,
        )
        .await
    }
}

enum CreateSuccessLineage<'a> {
    /// The bootstrap Workspace, its runtime receipt and its pinned roster.
    Cold(
        &'a Workspace,
        &'a layer3_adapter::wire::v4::BootstrapRuntimeResponse,
        &'a [AgentAdmission],
    ),
    Prepared(&'a PreparedCreateReceipt),
}

impl CreateSuccessLineage<'_> {
    fn pinned(&self) -> &[AgentAdmission] {
        match self {
            Self::Cold(_, _, pinned) => pinned,
            Self::Prepared(_) => &[],
        }
    }

    fn receipt(&self) -> Result<mongodb::bson::Document, SandboxStoreError> {
        #[derive(serde::Serialize)]
        struct ColdResult<'a> {
            workspace: &'a Workspace,
            bootstrap: &'a layer3_adapter::wire::v4::BootstrapRuntimeResponse,
        }

        match self {
            Self::Cold(workspace, bootstrap, _) => {
                mongodb::bson::serialize_to_document(&ColdResult {
                    workspace,
                    bootstrap,
                })
            }
            Self::Prepared(receipt) => mongodb::bson::serialize_to_document(&receipt.resources),
        }
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    }
}
