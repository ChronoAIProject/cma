use std::{sync::Arc, time::SystemTime};

use crate::agent_artifact_admission::valid_artifact_publication_key;
use crate::agent_artifact_authority::{
    check_artifact_publication_caller, check_artifact_read_caller, ArtifactPublicationActor,
};
use crate::agent_artifact_policy::{
    lookup_bound_artifact, select_artifact_service_page, ArtifactPageReadFailure,
};
use crate::rules::page_window;

use super::*;
use cma_types::{
    resource_access::{
        AccessError, AccessPurpose, ResourceActor, ResourceCapability, ResourceTarget,
    },
    AgentId, Caller,
};

pub struct AgentArtifactService<A: ArtifactAccess> {
    store: Arc<dyn AgentArtifactStore<A>>,
    access: Arc<A>,
}
impl<A: ArtifactAccess> AgentArtifactService<A> {
    // formal: blocked — AgentArtifactStore::agent_artifact_metadata and the live authority recheck are awaited. lookup_bound_artifact binds the requested ID to the returned row.
    pub async fn metadata(
        &self,
        caller: &Caller,
        context: Option<&A::Context>,
        credential: Option<&str>,
        id: &AgentId,
        artifact_id: &str,
    ) -> Result<AgentArtifactMetadata, A::Error> {
        tokio::time::timeout(ArtifactPublication::<A>::LIFETIME, async {
            let authorized = self.authorize(caller, context, credential, id).await?;
            if !valid_artifact_id(artifact_id) {
                return Err(A::StoreError::from(ArtifactStoreFailure::NotFound).into());
            }
            let binding = ArtifactBinding::from_snapshot(self.access.snapshot(&authorized))?;
            let row = self
                .store
                .agent_artifact_metadata(&binding, artifact_id)
                .await?
                .ok_or(A::StoreError::from(ArtifactStoreFailure::NotFound))?;
            row.validate()?;
            lookup_bound_artifact(&row.metadata.id, artifact_id, row.binding.view(), binding.view())
                .map_err(|_| A::StoreError::from(ArtifactStoreFailure::Corrupt))?;
            self.finish(&authorized, id).await?;
            Ok(row.metadata)
        })
        .await
        .map_err(|_| A::StoreError::from(ArtifactStoreFailure::Unavailable))?
    }

    // formal: no decision — Store the supplied artifact and access ports.
    pub fn new(store: Arc<dyn AgentArtifactStore<A>>, access: Arc<A>) -> Arc<Self> {
        Arc::new(Self { store, access })
    }

    // formal: blocked — CallerContext::validate_principal reads credential evidence and the resource and artifact ports are awaited. check_artifact_publication_caller checks the observed principal, actor and caller.
    /// CallerContext enables organization owners; legacy callers remain private
    /// personal owners. The body supplies no owner, actor, path or source URL.
    pub async fn publish(
        &self,
        caller: &Caller,
        context: Option<&A::Context>,
        credential: Option<&str>,
        agent_id: &AgentId,
        key: &str,
        body: PublishAgentArtifact,
    ) -> Result<AgentArtifactMetadata, A::Error> {
        let started_at = SystemTime::now();
        let deadline = tokio::time::Instant::now() + ArtifactPublication::<A>::LIFETIME;
        if !valid_artifact_publication_key(key.as_bytes()) {
            return Err(A::StoreError::from(ArtifactStoreFailure::Invalid).into());
        }
        let bytes = body.content().map_err(A::StoreError::from)?;
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        let (authorized, actor) = if let Some(context) = context {
            let context_caller = self.access.caller(context);
            let caller_capabilities = caller_capability_tags(caller);
            let context_capabilities = caller_capability_tags(context_caller);
            if !check_artifact_publication_caller(
                (caller.subject.as_str(), &caller_capabilities),
                (context_caller.subject.as_str(), &context_capabilities),
                || self.access.valid_principal(context),
                || match self.access.actor(context) {
                    ResourceActor::Human { subject } => {
                        ArtifactPublicationActor::Human(subject.as_str())
                    }
                    ResourceActor::Api {
                        subject,
                        delegation_id,
                    } => ArtifactPublicationActor::Api {
                        subject: subject.as_str(),
                        delegated: delegation_id.is_some(),
                    },
                    ResourceActor::Trigger { .. } | ResourceActor::Channel { .. } => {
                        ArtifactPublicationActor::Other
                    }
                },
            ) {
                return Err(AccessError::NotFound.into());
            }
            (
                self.access
                    .authorize(
                        context,
                        credential,
                        &target,
                        ResourceCapability::ManageSharing,
                        AccessPurpose::Mutation { started_at },
                    )
                    .await?,
                self.access.actor(context).clone(),
            )
        } else {
            (
                self.access
                    .authorize_personal(caller, &target, ResourceCapability::ManageSharing)
                    .await?,
                ResourceActor::Human {
                    subject: caller.subject.clone(),
                },
            )
        };
        let binding = ArtifactBinding::from_snapshot(self.access.snapshot(&authorized))?;
        let authorization = self.access.audit(
            &authorized,
            &actor,
            &target,
            ResourceCapability::ManageSharing,
        )?;
        let id = format!(
            "art_{}",
            super::types::digest(
                &serde_json::to_vec(&("agent-artifact-v1", &binding, key,))
                    .map_err(|_| A::StoreError::from(ArtifactStoreFailure::Invalid))?
            )
        );
        let record = StoredAgentArtifact {
            metadata: AgentArtifactMetadata {
                id,
                agent_id: agent_id.clone(),
                name: body.name,
                media_type: body.media_type,
                size_bytes: bytes.len() as u64,
                sha256: super::types::digest(&bytes),
                created_at: authorization.fields().captured_at.into(),
            },
            binding,
            authorization,
            content_base64: body.content_base64,
        };
        record.content()?;
        let publication = ArtifactPublication {
            access: self.access.clone(),
            authorized,
            record,
            deadline,
        };
        let value = tokio::time::timeout_at(deadline, self.store.publish_artifact(&publication))
            .await
            .map_err(|_| A::StoreError::from(ArtifactStoreFailure::Unavailable))??;
        Ok(value.metadata)
    }

    // formal: blocked — AgentArtifactStore::agent_artifacts and the live authority recheck are awaited. select_artifact_service_page checks the bound, lookahead ordering and exact continuation.
    pub async fn list(
        &self,
        caller: &Caller,
        context: Option<&A::Context>,
        credential: Option<&str>,
        id: &AgentId,
        page: &ArtifactPageRequest,
    ) -> Result<A::Page, A::Error> {
        tokio::time::timeout(ArtifactPublication::<A>::LIFETIME, async {
            let authorized = self.authorize(caller, context, credential, id).await?;
            page.validate().map_err(A::StoreError::from)?;
            let binding = ArtifactBinding::from_snapshot(self.access.snapshot(&authorized))?;
            let rows = self.store.agent_artifacts(&binding, page).await?;
            let observed: Vec<_> = rows
                .iter()
                .map(|row| (row.metadata.id.as_str(), row.binding.view()))
                .collect();
            let selected = select_artifact_service_page(
                &observed,
                usize::from(page.limit),
                page.cursor.as_deref(),
                binding.view(),
                |index| rows[index].validate(),
            )
            .map_err(|failure| match failure {
                ArtifactPageReadFailure::Corrupt => {
                    A::StoreError::from(ArtifactStoreFailure::Corrupt)
                }
                ArtifactPageReadFailure::Validation(_row_index, error) => error,
            })?;
            let next = selected.next.map(str::to_owned);
            let take = selected.take;
            let (rows, _) = page_window(rows, take);
            self.finish(&authorized, id).await?;
            Ok(self.access.page(AgentArtifactPage {
                items: rows.into_iter().map(|row| row.metadata).collect(),
                next,
            }))
        })
        .await
        .map_err(|_| A::StoreError::from(ArtifactStoreFailure::Unavailable))?
    }

    /// Returns buffered verified bytes only after the original authority and
    /// current grant/ancestry fence pass. No reusable signed download URL exists.
    // formal: blocked — AgentArtifactStore::agent_artifact and the live authority recheck are awaited. lookup_bound_artifact and artifact_content_integrity check identity and exact retained bytes.
    pub async fn read(
        &self,
        caller: &Caller,
        context: Option<&A::Context>,
        credential: Option<&str>,
        id: &AgentId,
        artifact_id: &str,
    ) -> Result<(AgentArtifactMetadata, Vec<u8>), A::Error> {
        tokio::time::timeout(ArtifactPublication::<A>::LIFETIME, async {
            let authorized = self.authorize(caller, context, credential, id).await?;
            if !valid_artifact_id(artifact_id) {
                return Err(A::StoreError::from(ArtifactStoreFailure::NotFound).into());
            }
            let binding = ArtifactBinding::from_snapshot(self.access.snapshot(&authorized))?;
            let row = self
                .store
                .agent_artifact(&binding, artifact_id)
                .await?
                .ok_or(A::StoreError::from(ArtifactStoreFailure::NotFound))?;
            lookup_bound_artifact(&row.metadata.id, artifact_id, row.binding.view(), binding.view())
                .map_err(|_| A::StoreError::from(ArtifactStoreFailure::Corrupt))?;
            let bytes = row.content()?;
            self.finish(&authorized, id).await?;
            Ok((row.metadata, bytes))
        })
        .await
        .map_err(|_| A::StoreError::from(ArtifactStoreFailure::Unavailable))?
    }

    // formal: core — A supplied context must match the original caller before the access port is called. | agent_artifact_authority::check_artifact_read_caller
    async fn authorize(
        &self,
        caller: &Caller,
        context: Option<&A::Context>,
        credential: Option<&str>,
        id: &AgentId,
    ) -> Result<A::Authority, A::Error> {
        let target = ResourceTarget::Agent {
            agent_id: id.clone(),
        };
        if let Some(context) = context {
            let context_caller = self.access.caller(context);
            let caller_capabilities = caller_capability_tags(caller);
            let context_capabilities = caller_capability_tags(context_caller);
            check_artifact_read_caller(
                (caller.subject.as_str(), &caller_capabilities),
                (context_caller.subject.as_str(), &context_capabilities),
            )
            .map_err(|_| AccessError::NotFound)?;
            self.access
                .authorize(
                    context,
                    credential,
                    &target,
                    ResourceCapability::ViewArtifacts,
                    AccessPurpose::Read,
                )
                .await
        } else {
            self.access
                .authorize_personal(caller, &target, ResourceCapability::ViewArtifacts)
                .await
        }
    }
    // formal: blocked — ArtifactAccess::current_read_snapshot is awaited. artifact_binding_matches compares every retained field before release.
    async fn finish(&self, authorized: &A::Authority, id: &AgentId) -> Result<(), A::Error> {
        let current = self
            .access
            .current_read_snapshot(
                authorized,
                &ResourceTarget::Agent {
                    agent_id: id.clone(),
                },
                ResourceCapability::ViewArtifacts,
            )
            .await?;
        if !ArtifactBinding::from_snapshot(&current)?.matches(&ArtifactBinding::from_snapshot(
            self.access.snapshot(authorized),
        )?) {
            return Err(A::StoreError::from(ArtifactStoreFailure::Conflict).into());
        }
        Ok(())
    }
}

// formal: no decision — Project every capability in the original set's iteration order.
fn caller_capability_tags(caller: &Caller) -> Vec<isize> {
    caller.authorization.iter().map(|item| item as isize).collect()
}
