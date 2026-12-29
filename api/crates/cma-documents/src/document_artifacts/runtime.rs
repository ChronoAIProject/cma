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
    async fn validate(
        &self,
        record: Option<&StoredDocument>,
    ) -> Result<(), DocumentError> {
        let current = self
            .auth
            .authenticate(self.capability)
            .await?;
        crate::rules::publication(
            current == self.requester,
            record.map(|r| (
                r.metadata.owner_subject == current.owner().as_str(),
                r.runtime_author_agent_id.as_deref() == Some(current.agent().as_str()),
            )),
        )
    }
}

impl<A: DocumentRuntimeAuthentication + ?Sized> Authenticated<'_, A> {
    fn caller(&self) -> Caller {
        Caller::new(
            self.requester.owner().clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        )
    }
}
impl DocumentService {
    pub async fn deliverable_for_agent<A: DocumentRuntimeAuthentication + ?Sized, T>(
        &self,
        auth: &A,
        capability: &str,
        id: &str,
        revision: u64,
        project: impl FnOnce(AgentId, &DocumentRevision) -> Result<T, DocumentError> + Send,
    ) -> Result<T, DocumentError> {
        let requester = auth
            .authenticate(capability)
            .await?;
        let guard = Authenticated {
            auth,
            capability,
            requester,
        };
        let record = self.authorize(&guard.caller(), id, None, false).await?;
        guard.validate(Some(&record)).await?;
        let metadata = record
            .revisions
            .iter()
            .find(|item| item.metadata.revision == revision)
            .ok_or(DocumentError::NotFound)?;
        let output = project(guard.requester.agent().clone(), &metadata.metadata)?;
        let current = self.authorize(&guard.caller(), id, None, false).await?;
        guard.validate(Some(&current)).await?;
        Ok(output)
    }

    /// Publish on behalf of the currently authenticated runtime owner. Caller
    /// supplied provenance is replaced with the exact confirmed Agent identity.
    pub async fn create_for_agent<A: DocumentRuntimeAuthentication + ?Sized>(
        &self,
        auth: &A,
        capability: &str,
        key: &str,
        mut body: CreateDocument,
    ) -> Result<DocumentView, DocumentError> {
        let requester = auth
            .authenticate(capability)
            .await?;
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
    pub async fn update_for_agent<A: DocumentRuntimeAuthentication + ?Sized>(
        &self,
        auth: &A,
        capability: &str,
        id: &str,
        key: &str,
        body: UpdateDocument,
    ) -> Result<DocumentView, DocumentError> {
        if body.title.as_ref().is_some_and(|v| !types::valid_title(v))
            || body
                .markdown
                .as_ref()
                .is_some_and(|v| !types::valid_markdown(v))
            || (body.title.is_none() && body.markdown.is_none())
        {
            return Err(DocumentError::Invalid);
        }
        let requester = auth
            .authenticate(capability)
            .await?;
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

fn runtime_key(requester: &impl DocumentRuntimeIdentity, key: &str) -> Result<String, DocumentError> {
    super::service::operation_key(key)?;
    types::fingerprint(&("runtime_document", requester.agent().as_str(), key))
}
