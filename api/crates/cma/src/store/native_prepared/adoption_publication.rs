//! Commits receipt-qualified parent and child readiness together.
use super::unavailable;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker::native_create::{ColdCreateReceipt, PreparedCreateReceipt};
use crate::store::sandbox_admission::atomic_create::create_publication_at;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::MongoSandboxCredentialStore;
use cma_pools::member_custody::create_receipt_belongs;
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
    // formal: blocked — Publish a cold Create only with the bootstrap receipt of its own operation. | MongoDB transaction | cma_pools::member_custody::create_receipt_belongs decides before any read. A foreign receipt is a conflict. | sandbox::worker_tests::installing_publication_tests::installing_publication_recovers_under_both_worker_modes
    pub(crate) async fn commit_cold_create(
        &self,
        ctx: &OperationContext,
        custody: &MongoSandboxCredentialStore,
        receipt: ColdCreateReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let operation = ctx.keys().supervisor_operation_key("bootstrap");
        if !create_receipt_belongs(
            false,
            ctx.lease.op_kind,
            (receipt.bootstrap.authority_fence, ctx.lease.op_fence),
            (&receipt.bootstrap.receipt.rt_op_id, operation.as_str()),
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let committed_at = create_publication_at(self, ctx, at).await?;
        let at = committed_at.as_str();
        let workspace = receipt.ready_workspace(at)?;
        let pinned = pinned_agents::admissions(receipt.pinned_agents.as_ref(), &workspace, at)?;
        self.commit_create_success(
            ctx,
            custody,
            &receipt.parent,
            &receipt.credential,
            CreateSuccessLineage::Cold(&workspace, &receipt.bootstrap, &pinned),
            at,
        )
        .await
    }

    // formal: blocked — Publish a prepared Create only with the resource receipt of its own operation. | MongoDB transaction | cma_pools::member_custody::create_receipt_belongs decides before any read. A foreign receipt is a conflict. | store::native_prepared::adoption::publication::publication_session::tests::a_settled_create_replays_by_reads_alone_after_its_deadline
    pub(crate) async fn commit_prepared_create(
        &self,
        ctx: &OperationContext,
        custody: &MongoSandboxCredentialStore,
        receipt: PreparedCreateReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let operation = ctx
            .keys()
            .supervisor_operation_key("prepare_agent_resources");
        if !create_receipt_belongs(
            true,
            ctx.lease.op_kind,
            (receipt.resources.authority_fence, ctx.lease.op_fence),
            (&receipt.resources.receipt.rt_op_id, operation.as_str()),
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
