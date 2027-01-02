//! Give the core store's attachment reader the ownership of this store.
use cma_core_store::agent_runtime_attachment::witness::{
    self, AttachmentRead, OwnerCheck, ProvedStartup, RetainedChoice,
};
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::{OwnershipStore, OwnershipToken};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::bson::Document;

use super::{retained_choice_warning, sandbox_mongo::MongoSandboxStore};

mod control;

pub(crate) use cma_core_store::agent_runtime_attachment::{decode, FIELD};
pub(crate) use control::RetainedControlHandoff;
pub(crate) use witness::RuntimeAttachmentWitness;

fn check_owner<'a>(
    store: &'a MongoSandboxStore,
    owner: &'a OwnershipToken,
) -> BoxFuture<'a, OwnerCheck> {
    Box::pin(async move {
        match &store.agent_ownership {
            Some(ownership) => Some(ownership.check(owner).await),
            None => None,
        }
    })
}

// formal: no decision — Lend the revision and the stored value of the retained choice warning.
fn read_choice(row: &Document, agent: &Agent) -> RetainedChoice {
    RetainedChoice {
        application_revision: retained_choice_warning::applied_revision(row, agent),
        observation: row.get(retained_choice_warning::FIELD).cloned(),
    }
}

impl MongoSandboxStore {
    pub(crate) async fn read_runtime_attachment(
        &self,
        owner: &OwnershipToken,
        startup: Option<ProvedStartup<'_>>,
    ) -> Result<Option<RuntimeAttachmentWitness>, SandboxStoreError> {
        let source = AttachmentRead {
            store: self,
            core: self.core(),
            read_agent: super::agents::read_agent,
            read_sandbox: super::sandboxes::read_sandbox,
            reopens: crate::sandbox::worker::belongs_to_sandbox_reopen,
            check_owner,
            read_choice,
        };
        witness::read_runtime_attachment(&source, owner, startup).await
    }
}
