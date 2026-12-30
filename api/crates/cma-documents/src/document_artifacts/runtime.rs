//! Runtime publishing derives ownership from the confirmed native conversation.
use super::*;
use crate::{Authorization, Caller, Capability, SubjectId};
use cma_types::AgentId;

pub trait DocumentRuntimeIdentity: Eq + Send + Sync {
    fn owner(&self) -> &SubjectId;
    fn agent(&self) -> &AgentId;
    /// Borrow runtime data and encode the original retained creation provenance.
    fn requester_evidence(&self) -> crate::rules::DocumentRequesterEvidence<'_>;
}

#[async_trait::async_trait]
pub trait DocumentRuntimeAuthentication: Send + Sync {
    type Identity: DocumentRuntimeIdentity;

    async fn authenticate(&self, capability: &str) -> Result<Self::Identity, DocumentError>;
}

#[async_trait::async_trait]
pub(super) trait RuntimeGuard: Sync {
    async fn validate(&self, record: Option<&StoredDocument>) -> Result<(), DocumentError>;
}

struct Authenticated<'a, A: DocumentRuntimeAuthentication + ?Sized> {
    auth: &'a A,
    capability: &'a str,
    requester: A::Identity,
}
#[async_trait::async_trait]
impl<A: DocumentRuntimeAuthentication + ?Sized> RuntimeGuard for Authenticated<'_, A> {
    // formal: blocked — DocumentRuntimeAuthentication::authenticate returns the current requester. runtime_request_authority binds the exact authenticated requester and recorded owner and agent.
    async fn validate(&self, record: Option<&StoredDocument>) -> Result<(), DocumentError> {
        let current = self.auth.authenticate(self.capability).await?;
        crate::rules::runtime_request_authority(
            (
                current.owner().as_str(),
                current.agent().as_str(),
                current.requester_evidence(),
            ),
            (
                self.requester.owner().as_str(),
                self.requester.agent().as_str(),
                self.requester.requester_evidence(),
            ),
            record.map(|r| {
                (
                    r.metadata.owner_subject.as_str(),
                    r.runtime_author_agent_id.as_deref(),
                )
            }),
        )
    }
}

impl<A: DocumentRuntimeAuthentication + ?Sized> Authenticated<'_, A> {
    // formal: no decision — Project the authenticated owner into a document caller.
    fn caller(&self) -> Caller {
        Caller::new(
            self.requester.owner().clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        )
    }
}
impl DocumentService {
    // formal: blocked — DocumentRuntimeAuthentication::authenticate, DocumentStore::get and the supplied project callback supply the delivery outcomes. source_entry and fresh_delivery cover revision choice and both final checks.
    pub async fn deliverable_for_agent<A: DocumentRuntimeAuthentication + ?Sized, T>(
        &self,
        auth: &A,
        capability: &str,
        id: &str,
        revision: u64,
        project: impl FnOnce(AgentId, &DocumentRevision) -> Result<T, DocumentError> + Send,
    ) -> Result<T, DocumentError> {
        let requester = auth.authenticate(capability).await?;
        let guard = Authenticated {
            auth,
            capability,
            requester,
        };
        let record = self.authorize(&guard.caller(), id, None, false).await?;
        guard.validate(Some(&record)).await?;
        let metadata = crate::rules::source_entry(
            &record.revisions,
            Some(revision),
            record.metadata.source_revision,
        )?;
        let output = project(guard.requester.agent().clone(), &metadata.metadata)?;
        let current = self.authorize(&guard.caller(), id, None, false).await;
        let validated = match &current {
            Ok(record) => guard.validate(Some(record)).await,
            Err(_) => Ok(()),
        };
        crate::rules::fresh_delivery(output, current.map(|_| ()), validated)
    }

    /// Publish on behalf of the currently authenticated runtime owner. Caller
    /// supplied provenance is replaced with the exact confirmed Agent identity.
    // formal: blocked — DocumentRuntimeAuthentication::authenticate supplies the requester. runtime_creation_subject selects its owner and overwrites the origin, and create_guarded rechecks the requester before persistence.
    pub async fn create_for_agent<A: DocumentRuntimeAuthentication + ?Sized>(
        &self,
        auth: &A,
        capability: &str,
        key: &str,
        mut body: CreateDocument,
    ) -> Result<DocumentView, DocumentError> {
        let requester = auth.authenticate(capability).await?;
        let key = runtime_key(&requester, key)?;
        let subject = crate::rules::runtime_creation_subject(
            requester.owner().as_str(),
            requester.agent().as_str(),
            &mut body.origin_agent_id,
        );
        let caller = Caller::new(
            SubjectId::new(subject),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        let guard = Authenticated {
            auth,
            capability,
            requester,
        };
        self.create_guarded(&caller, &key, body, Some(&guard)).await
    }
    /// A runtime can revise only its own attributed documents; every replay and
    /// metadata commit revalidates the original runtime/conversation authority.
    // formal: blocked — DocumentRuntimeAuthentication::authenticate supplies the current Agent after valid_update. mutate_guarded then rechecks it at the async mutation boundary.
    pub async fn update_for_agent<A: DocumentRuntimeAuthentication + ?Sized>(
        &self,
        auth: &A,
        capability: &str,
        id: &str,
        key: &str,
        body: UpdateDocument,
    ) -> Result<DocumentView, DocumentError> {
        if !crate::rules::valid_update(
            body.title.as_deref().map(types::valid_title),
            body.markdown.as_deref().map(types::valid_markdown),
        ) {
            return Err(DocumentError::Invalid);
        }
        let requester = auth.authenticate(capability).await?;
        let key = runtime_key(&requester, key)?;
        let guard = Authenticated {
            auth,
            capability,
            requester,
        };
        Ok(self
            .mutate_guarded(
                &guard.caller(),
                id,
                None,
                &key,
                super::mutation::Command::Update(body),
                Some(&guard),
            )
            .await?
            .document)
    }
}

// formal: blocked — serde_json::to_vec in fingerprint encodes the Agent-scoped tuple before SHA-256. operation_key_bytes checks the original key.
fn runtime_key(
    requester: &impl DocumentRuntimeIdentity,
    key: &str,
) -> Result<String, DocumentError> {
    super::service::operation_key(key)?;
    types::fingerprint(&("runtime_document", requester.agent().as_str(), key))
}
