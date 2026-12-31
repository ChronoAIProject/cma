//! Give the core store's attachment reader the rows and the ownership of this store.
use cma_core_store::agent_runtime_attachment::witness::{self, AttachmentSource, ProvedStartup};
use cma_core_store::CoreStore;
use layer2_core::agent_ownership::{OwnershipError, OwnershipStore, OwnershipToken};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, Sandbox};
use mongodb::bson::Document;

use super::sandbox_mongo::MongoSandboxStore;

pub(crate) use cma_core_store::agent_runtime_attachment::{decode, FIELD};
pub(crate) use witness::RuntimeAttachmentWitness;

impl AttachmentSource for MongoSandboxStore {
    fn core_store(&self) -> &CoreStore {
        self.core()
    }

    fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
        super::agents::read_agent(row)
    }

    fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
        super::sandboxes::read_sandbox(row)
    }

    fn reopens(sandbox: &Sandbox, operation: &str, fence: u64) -> bool {
        crate::sandbox::worker::belongs_to_sandbox_reopen(sandbox, operation, fence)
    }

    async fn check_owner(&self, owner: &OwnershipToken) -> Option<Result<(), OwnershipError>> {
        match &self.agent_ownership {
            Some(ownership) => Some(ownership.check(owner).await),
            None => None,
        }
    }
}

impl MongoSandboxStore {
    pub(crate) async fn read_runtime_attachment(
        &self,
        owner: &OwnershipToken,
        startup: Option<ProvedStartup<'_>>,
    ) -> Result<Option<RuntimeAttachmentWitness>, SandboxStoreError> {
        witness::read_runtime_attachment(self, owner, startup).await
    }
}
