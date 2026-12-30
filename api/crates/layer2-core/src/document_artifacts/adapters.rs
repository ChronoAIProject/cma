use super::*;
use crate::{
    account_deletion::AccountStanding,
    sandbox::{
        agent_access::AgentAccessError,
        agent_access_tool::{AgentAccessRequester, AgentAccessToolAuthenticator},
        answer_deliverables::DeliverableDescription,
    },
    AgentId, PublicIdentity, StoreError, SubjectId, UserDirectory,
};
use cma_documents::deliverable_runtime_authority::{
    runtime_requester_matches, DeliverableRuntimeBinding, RuntimeRequesterView,
};
use std::{collections::BTreeMap, sync::Arc};

pub struct DocumentStanding(pub Arc<dyn AccountStanding>);

#[async_trait::async_trait]
impl DocumentAccountStanding for DocumentStanding {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, DocumentError> {
        self.0
            .erasing(subject)
            .await
            .map_err(|_| DocumentError::Unavailable)
    }

    async fn authoritative(&self, subject: &SubjectId) -> Result<bool, DocumentError> {
        self.0
            .authoritative(subject)
            .await
            .map_err(|_| DocumentError::Unavailable)
    }
}

#[async_trait::async_trait]
impl DocumentRecipientDirectory for UserDirectory {
    async fn display_names(
        &self,
        subjects: &[SubjectId],
    ) -> Result<BTreeMap<String, String>, StoreError> {
        self.display_names(subjects).await
    }

    async fn exact_user(&self, subject: &SubjectId) -> Result<Option<PublicIdentity>, StoreError> {
        Ok(self.exact_user(subject).await?.map(|user| user.identity))
    }

    async fn share_recipients(&self, text: &str) -> Result<Vec<PublicIdentity>, StoreError> {
        self.share_recipients(text).await
    }
}

impl DocumentRuntimeIdentity for AgentAccessRequester {
    fn owner(&self) -> &SubjectId {
        &self.owner
    }

    fn agent(&self) -> &AgentId {
        &self.agent_id
    }

    // formal: core — Compare both requester records and their creation provenance. | deliverable_runtime_authority::runtime_requester_matches
    fn matches_runtime_readback(&self, expected: &Self) -> bool {
        runtime_requester_matches(runtime_requester(self), runtime_requester(expected), || {
            self.creation == expected.creation
        })
    }
}

// formal: no decision — Borrow the original authenticated IDs and runtime binding fields.
fn runtime_requester(requester: &AgentAccessRequester) -> RuntimeRequesterView<'_> {
    RuntimeRequesterView {
        agent: requester.agent_id.as_str(),
        owner: requester.owner.as_str(),
        sandbox: requester.sandbox_id.as_str(),
        conversation: &requester.conversation,
        runtime: DeliverableRuntimeBinding {
            boot_id: requester.runtime.boot_id.as_deref(),
            runtime_id: &requester.runtime.runtime_id,
            runtime_version: &requester.runtime.runtime_version,
            provision_generation: requester.runtime.provision_generation,
            bound_at: &requester.runtime.bound_at,
        },
    }
}

#[async_trait::async_trait]
impl DocumentRuntimeAuthentication for dyn AgentAccessToolAuthenticator + '_ {
    type Identity = AgentAccessRequester;

    async fn authenticate(&self, capability: &str) -> Result<Self::Identity, DocumentError> {
        AgentAccessToolAuthenticator::authenticate(self, capability)
            .await
            .map_err(authority_error)
    }
}

pub async fn deliverable_for_agent(
    service: &DocumentService,
    auth: &dyn AgentAccessToolAuthenticator,
    capability: &str,
    id: &str,
    revision: u64,
) -> Result<DeliverableDescription, DocumentError> {
    cma_documents::document_artifacts::deliverable_for_agent(
        service, auth, capability, id, revision,
    )
    .await
}

fn authority_error(error: AgentAccessError) -> DocumentError {
    match error {
        AgentAccessError::AccountDeletionInProgress => DocumentError::AccountDeletionInProgress,
        AgentAccessError::Forbidden
        | AgentAccessError::NotFound
        | AgentAccessError::OwnerAuthorityRequired
        | AgentAccessError::ServiceConnectionRequired => DocumentError::NotFound,
        AgentAccessError::Unavailable | AgentAccessError::CatalogUnavailable => {
            DocumentError::Unavailable
        }
        AgentAccessError::Invalid => DocumentError::Invalid,
        AgentAccessError::Conflict
        | AgentAccessError::StaleGithubApproval
        | AgentAccessError::CatalogChanged
        | AgentAccessError::CatalogSlugCollision
        | AgentAccessError::CatalogUnlisted => DocumentError::Conflict,
    }
}
