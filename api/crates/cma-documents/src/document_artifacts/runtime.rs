//! Runtime publishing derives ownership from the confirmed native conversation.
use super::*;
use crate::{Authorization, Caller, Capability, SubjectId};
use cma_types::AgentId;

pub trait DocumentRuntimeIdentity: Eq + Send + Sync {
    fn owner(&self) -> &SubjectId;
    fn agent(&self) -> &AgentId;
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
    // formal: blocked — Authenticate again and compare the full requester and stored attribution.
    async fn validate(&self, record: Option<&StoredDocument>) -> Result<(), DocumentError> {
        let current = self.auth.authenticate(self.capability).await?;
        crate::rules::publication(
            current == self.requester,
            record.map(|r| {
                (
                    r.metadata.owner_subject == current.owner().as_str(),
                    r.runtime_author_agent_id.as_deref() == Some(current.agent().as_str()),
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
    // formal: blocked — Recheck runtime identity and document authority before returning the selected revision.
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
        let index = crate::rules::select_revision(
            &record.revisions,
            Some(revision),
            record.metadata.source_revision,
        )?;
        let metadata = &record.revisions[index];
        let output = project(guard.requester.agent().clone(), &metadata.metadata)?;
        let current = self.authorize(&guard.caller(), id, None, false).await?;
        crate::rules::release(output, guard.validate(Some(&current)).await)
    }

    /// Publish on behalf of the currently authenticated runtime owner. Caller
    /// supplied provenance is replaced with the exact confirmed Agent identity.
    // formal: blocked — Bind origin and operation identity to the authenticated Agent before creation.
    pub async fn create_for_agent<A: DocumentRuntimeAuthentication + ?Sized>(
        &self,
        auth: &A,
        capability: &str,
        key: &str,
        mut body: CreateDocument,
    ) -> Result<DocumentView, DocumentError> {
        let requester = auth.authenticate(capability).await?;
        let key = runtime_key(&requester, key)?;
        body.origin_agent_id = Some(requester.agent().to_string());
        let guard = Authenticated {
            auth,
            capability,
            requester,
        };
        self.create_guarded(&guard.caller(), &key, body, Some(&guard))
            .await
    }
    /// A runtime can revise only its own attributed documents; every replay and
    /// metadata commit revalidates the original runtime/conversation authority.
    // formal: blocked — Validate the edit before authentication and recheck the original Agent during mutation.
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

// formal: blocked — Validate the operation key before hashing the Agent-scoped request.
fn runtime_key(
    requester: &impl DocumentRuntimeIdentity,
    key: &str,
) -> Result<String, DocumentError> {
    super::service::operation_key(key)?;
    types::fingerprint(&("runtime_document", requester.agent().as_str(), key))
}
