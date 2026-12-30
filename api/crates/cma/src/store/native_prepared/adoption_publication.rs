//! Commits receipt-qualified parent and child readiness together.
use super::unavailable;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker::native_create::{ColdCreateReceipt, PreparedCreateReceipt};
use crate::store::sandbox_admission::atomic_create::create_publication_at;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::MongoSandboxCredentialStore;
use cma_platform::profiles::pinned_agents::{self, PinnedAgentReadError};
use layer2_core::profiles::{AgentProfileRevision, WorkspaceProfileSnapshot};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::AgentAdmission;
use layer2_core::sandbox::{SandboxStoreError, Workspace};

#[path = "adoption_children.rs"]
mod children;
#[path = "adoption_publication/commit.rs"]
mod commit;
#[path = "adoption_publication/publication_session.rs"]
mod publication_session;
#[path = "adoption_settlement.rs"]
mod settlement;

impl MongoSandboxStore {
    pub(crate) async fn read_pinned_agent_revisions(
        &self,
        profile: &WorkspaceProfileSnapshot,
    ) -> Result<Vec<AgentProfileRevision>, SandboxStoreError> {
        let database = self.client.database(&self.agents.namespace().db);
        pinned_agents::read_pinned_agent_revisions(
            &database,
            &profile.content.agent_profiles,
            crate::store::agent_profiles::read_revision,
        )
        .await
        .map_err(|error| match error {
            PinnedAgentReadError::Driver(error) => {
                SandboxStoreError::Unavailable(error.to_string())
            }
            error => SandboxStoreError::Corrupt(error.to_string()),
        })
    }

    pub(crate) async fn commit_cold_create(
        &self,
        ctx: &OperationContext,
        custody: &MongoSandboxCredentialStore,
        receipt: ColdCreateReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || receipt.bootstrap.authority_fence != ctx.lease.op_fence
            || receipt.bootstrap.receipt.rt_op_id
                != ctx.keys().supervisor_operation_key("bootstrap").as_str()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let committed_at = create_publication_at(self, ctx, at).await?;
        let at = committed_at.as_str();
        let workspace = receipt.ready_workspace(at)?;
        let resolved = receipt
            .pinned_agents
            .as_ref()
            .map(|pinned| (pinned.revisions.as_slice(), &pinned.capabilities));
        let pinned = pinned_agents::admissions(
            workspace.profile.content.agent_profiles.len(),
            resolved,
            |index, revision, capabilities| {
                AgentAdmission::workspace_profile_slot(
                    &workspace,
                    index,
                    revision,
                    capabilities.clone(),
                    at.to_owned(),
                )
                .ok()
            },
        )
        .ok_or(SandboxStoreError::InvalidTransaction(
            "Create Workspace roster is unresolved",
        ))?;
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

    pub(crate) async fn commit_prepared_create(
        &self,
        ctx: &OperationContext,
        custody: &MongoSandboxCredentialStore,
        receipt: PreparedCreateReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::ClaimPreparedSandbox
            || receipt.resources.authority_fence != ctx.lease.op_fence
            || receipt.resources.receipt.rt_op_id
                != ctx
                    .keys()
                    .supervisor_operation_key("prepare_agent_resources")
                    .as_str()
        {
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
