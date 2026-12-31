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
