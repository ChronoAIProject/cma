use super::*;
use crate::{
    account_deletion::AccountStanding,
    sandbox::{
        agent_access::AgentAccessError,
        agent_access_tool::{AgentAccessRequester, AgentAccessToolAuthenticator},
        answer_deliverables::{DeliverableDescription, DeliverableReference},
    },
    AgentId, PublicIdentity, StoreError, SubjectId, UserDirectory,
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

#[derive(PartialEq, Eq)]
pub struct DocumentAgentIdentity(AgentAccessRequester);

impl DocumentRuntimeIdentity for DocumentAgentIdentity {
    fn owner(&self) -> &SubjectId {
        &self.0.owner
    }

    fn agent(&self) -> &AgentId {
        &self.0.agent_id
    }

    // formal: blocked — Serde JSON encodes all retained creation provenance. The runtime fields are direct projections consumed by runtime_request_authority.
    fn requester_evidence(&self) -> cma_documents::rules::DocumentRequesterEvidence<'_> {
        let crate::sandbox::RuntimeBinding {
            boot_id,
            runtime_id,
            runtime_version,
            provision_generation,
            bound_at,
        } = &self.0.runtime;
        cma_documents::rules::DocumentRequesterEvidence {
            sandbox: self.0.sandbox_id.as_str(),
            conversation: &self.0.conversation,
            runtime: (
                runtime_id,
                runtime_version,
                bound_at,
                boot_id.as_deref(),
                *provision_generation,
            ),
            creation: serde_json::to_vec(&self.0.creation)
                .expect("retained creation evidence serializes"),
        }
    }
}

#[async_trait::async_trait]
impl DocumentRuntimeAuthentication for dyn AgentAccessToolAuthenticator + '_ {
    type Identity = DocumentAgentIdentity;

    async fn authenticate(&self, capability: &str) -> Result<Self::Identity, DocumentError> {
        AgentAccessToolAuthenticator::authenticate(self, capability)
            .await
            .map(DocumentAgentIdentity)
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
    service
        .deliverable_for_agent(auth, capability, id, revision, |agent, metadata| {
            let reference = DeliverableReference::document(agent, id.into(), metadata);
            let marker = reference.marker().map_err(|_| DocumentError::Invalid)?;
            Ok(DeliverableDescription { reference, marker })
        })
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
