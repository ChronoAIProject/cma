use cma_documents::{
    agent_artifact_requests::InvalidAgentArtifactRequest,
    agent_artifact_store_page::artifact_store_page,
    agent_artifacts::{
        artifact_from_table, artifact_page_from_table, publish_to_artifact_table,
        AgentArtifactPage, AgentArtifactService, AgentArtifactStore, ArtifactAccess,
        ArtifactAncestry, ArtifactAudit, ArtifactAuditFields, ArtifactBinding, ArtifactPageRequest,
        ArtifactPublication, ArtifactSnapshot, ArtifactStoreFailure, ArtifactWorktree,
        PublishAgentArtifact, StoredAgentArtifact, StoredAgentArtifactMetadata,
    },
};
use cma_types::{
    resource_access::{
        AccessError, AccessPurpose, ResourceActor, ResourceCapability, ResourceOwner,
        ResourceScope, ResourceTarget, SharingIsolation,
    },
    AgentId, Authorization, Caller, Capability, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

const CREATED: &str = "2026-01-01T00:00:00Z";

#[derive(Debug, thiserror::Error)]
pub(super) enum ArtifactFixtureError {
    #[error(transparent)]
    Store(#[from] ArtifactStoreFailure),
    #[error(transparent)]
    Access(#[from] AccessError),
}

#[derive(Debug, thiserror::Error)]
pub(super) enum FixtureStoreError {
    #[error(transparent)]
    Failure(#[from] ArtifactStoreFailure),
    #[error(transparent)]
    Invalid(#[from] InvalidAgentArtifactRequest),
}

impl From<FixtureStoreError> for ArtifactFixtureError {
    fn from(error: FixtureStoreError) -> Self {
        match error {
            FixtureStoreError::Failure(error) => error.into(),
            FixtureStoreError::Invalid(_) => ArtifactStoreFailure::Invalid.into(),
        }
    }
}

#[derive(Clone)]
pub(super) struct Snapshot {
    scope: ResourceScope,
    agent: AgentId,
    workspace: WorkspaceId,
    worktree: WorktreeId,
    created: &'static str,
    revision: u64,
}

impl ArtifactSnapshot for Snapshot {
    type Error = FixtureStoreError;
    type Fence = (String, String, u64);

    fn ancestry(&self) -> ArtifactAncestry<'_> {
        ArtifactAncestry {
            sandbox: (&self.scope.sandbox_id, CREATED),
            agent: Some((&self.agent, self.created)),
            workspace: Some((&self.workspace, CREATED)),
            worktree: Some(ArtifactWorktree {
                id: &self.worktree,
                name: "worktree",
                path: "/home/cma/worktree",
                branch: "main",
                base_commit: "base",
            }),
        }
    }

    fn scope(&self, target: &ResourceTarget) -> Result<ResourceScope, Self::Error> {
        assert_eq!(
            target,
            &ResourceTarget::Agent {
                agent_id: self.agent.clone()
            }
        );
        Ok(self.scope.clone())
    }

    fn fence(&self) -> Self::Fence {
        ("layout".into(), "policy".into(), self.revision)
    }

    fn fence_fields(fence: &Self::Fence) -> (&str, &str, u64) {
        (&fence.0, &fence.1, fence.2)
    }
}

#[derive(Clone)]
pub(super) struct Audit {
    target: ResourceTarget,
    actor: ResourceActor,
    scope: ResourceScope,
    capability: ResourceCapability,
}

impl ArtifactAudit for Audit {
    type Error = FixtureStoreError;

    fn fields(&self) -> ArtifactAuditFields<'_> {
        ArtifactAuditFields {
            target: &self.target,
            owner: &self.scope.owner,
            actor: &self.actor,
            sandbox_id: &self.scope.sandbox_id,
            sandbox_created_at: CREATED,
            capability: self.capability,
            captured_at: CREATED,
        }
    }

    fn validate(&self) -> Result<(), Self::Error> {
        Ok(())
    }
}

pub(super) struct ArtifactFixture {
    admitted: Snapshot,
    live: Mutex<Snapshot>,
    revoked: AtomicBool,
    rows: Mutex<HashMap<String, StoredAgentArtifact<Audit>>>,
}

impl ArtifactFixture {
    pub(super) fn service(
        caller: &Caller,
        agent: &AgentId,
    ) -> (Arc<Self>, Arc<AgentArtifactService<Self>>) {
        let admitted = Snapshot {
            scope: ResourceScope {
                sandbox_id: SandboxId("sandbox".into()),
                agent_id: Some(agent.clone()),
                owner: ResourceOwner::Person {
                    subject: caller.subject.clone(),
                },
                sharing_isolation: SharingIsolation::Unproved,
            },
            agent: agent.clone(),
            workspace: WorkspaceId("workspace".into()),
            worktree: WorktreeId("worktree".into()),
            created: CREATED,
            revision: 1,
        };
        let fixture = Arc::new(Self {
            live: Mutex::new(admitted.clone()),
            admitted,
            revoked: AtomicBool::new(false),
            rows: Mutex::new(HashMap::new()),
        });
        let service = AgentArtifactService::new(fixture.clone(), fixture.clone());
        (fixture, service)
    }
}

#[async_trait::async_trait]
impl ArtifactAccess for ArtifactFixture {
    type Context = (Caller, ResourceActor);
    type Authority = Snapshot;
    type Snapshot = Snapshot;
    type Audit = Audit;
    type Page = AgentArtifactPage;
    type StoreError = FixtureStoreError;
    type Error = ArtifactFixtureError;

    fn page(&self, page: AgentArtifactPage) -> Self::Page {
        page
    }
    fn caller<'a>(&self, context: &'a Self::Context) -> &'a Caller {
        &context.0
    }
    fn actor<'a>(&self, context: &'a Self::Context) -> &'a ResourceActor {
        &context.1
    }
    fn valid_principal(&self, _: &Self::Context) -> bool {
        true
    }
    fn snapshot<'a>(&self, authority: &'a Snapshot) -> &'a Snapshot {
        authority
    }

    fn require(&self, _: &Snapshot, _: ResourceCapability) -> Result<(), AccessError> {
        if self.revoked.load(Ordering::Relaxed) {
            Err(AccessError::Forbidden)
        } else {
            Ok(())
        }
    }

    fn audit(
        &self,
        authority: &Snapshot,
        actor: &ResourceActor,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<Audit, Self::Error> {
        Ok(Audit {
            target: target.clone(),
            actor: actor.clone(),
            scope: authority.scope.clone(),
            capability,
        })
    }

    async fn authorize(
        &self,
        context: &Self::Context,
        _: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        _: AccessPurpose,
    ) -> Result<Snapshot, Self::Error> {
        self.authorize_personal(&context.0, target, capability)
            .await
    }

    async fn authorize_personal(
        &self,
        caller: &Caller,
        target: &ResourceTarget,
        _: ResourceCapability,
    ) -> Result<Snapshot, Self::Error> {
        if self.admitted.scope.owner
            != (ResourceOwner::Person {
                subject: caller.subject.clone(),
            })
        {
            return Err(AccessError::NotFound.into());
        }
        self.admitted.scope(target)?;
        Ok(self.admitted.clone())
    }

    async fn current_read_snapshot(
        &self,
        _: &Snapshot,
        _: &ResourceTarget,
        _: ResourceCapability,
    ) -> Result<Snapshot, Self::Error> {
        Ok(self.live.lock().unwrap().clone())
    }
}

#[async_trait::async_trait]
impl AgentArtifactStore<ArtifactFixture> for ArtifactFixture {
    async fn publish_artifact(
        &self,
        request: &ArtifactPublication<ArtifactFixture>,
    ) -> Result<StoredAgentArtifact<Audit>, ArtifactFixtureError> {
        let mut rows = self.rows.lock().unwrap();
        let live = self.live.lock().unwrap();
        publish_to_artifact_table::<Self>(&mut rows, &live, request)
    }

    async fn agent_artifacts(
        &self,
        binding: &ArtifactBinding,
        page: &ArtifactPageRequest,
    ) -> Result<Vec<StoredAgentArtifactMetadata<Audit>>, FixtureStoreError> {
        Ok(artifact_page_from_table(
            &self.rows.lock().unwrap(),
            binding,
            artifact_store_page(page.limit, page.cursor.as_deref()),
        ))
    }

    async fn agent_artifact(
        &self,
        binding: &ArtifactBinding,
        id: &str,
    ) -> Result<Option<StoredAgentArtifact<Audit>>, FixtureStoreError> {
        Ok(artifact_from_table(&self.rows.lock().unwrap(), binding, id))
    }
}

pub(super) fn owner() -> Caller {
    Caller::new(
        SubjectId::new("owner"),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

fn upload(content_base64: &str) -> PublishAgentArtifact {
    PublishAgentArtifact {
        name: "report.txt".into(),
        media_type: "text/plain".into(),
        content_base64: content_base64.into(),
    }
}

#[tokio::test]
async fn artifact_service_preserves_publication_and_read_authority() {
    let owner = owner();
    let agent = AgentId("agent".into());
    let (fixture, service) = ArtifactFixture::service(&owner, &agent);
    let first = service
        .publish(&owner, None, None, &agent, "first", upload("eA=="))
        .await
        .unwrap();
    let replay = service
        .publish(&owner, None, None, &agent, "first", upload("eA=="))
        .await
        .unwrap();
    assert_eq!(first, replay);
    assert!(matches!(
        service
            .publish(&owner, None, None, &agent, "first", upload("eQ=="))
            .await,
        Err(ArtifactFixtureError::Store(
            ArtifactStoreFailure::IdempotencyConflict
        ))
    ));
    let second = service
        .publish(&owner, None, None, &agent, "second", upload("eQ=="))
        .await
        .unwrap();
    let mut ids = [first.id.clone(), second.id.clone()];
    ids.sort();
    let page = ArtifactPageRequest {
        limit: 1,
        cursor: None,
    };
    let listed = service
        .list(&owner, None, None, &agent, &page)
        .await
        .unwrap();
    assert_eq!(listed.items[0].id, ids[0]);
    assert_eq!(listed.next.as_deref(), Some(ids[0].as_str()));
    assert_eq!(
        service
            .metadata(&owner, None, None, &agent, &first.id)
            .await
            .unwrap(),
        first
    );
    assert_eq!(
        service
            .read(&owner, None, None, &agent, &first.id)
            .await
            .unwrap()
            .1,
        b"x"
    );

    fixture.live.lock().unwrap().revision = 2;
    assert!(matches!(
        service
            .publish(&owner, None, None, &agent, "third", upload("eA=="))
            .await,
        Err(ArtifactFixtureError::Store(ArtifactStoreFailure::Conflict))
    ));
    fixture.revoked.store(true, Ordering::Relaxed);
    assert!(matches!(
        service
            .publish(&owner, None, None, &agent, "first", upload("eA=="))
            .await,
        Err(ArtifactFixtureError::Access(AccessError::Forbidden))
    ));
    fixture.live.lock().unwrap().created = "2026-01-02T00:00:00Z";
    assert!(matches!(
        service.read(&owner, None, None, &agent, &first.id).await,
        Err(ArtifactFixtureError::Store(ArtifactStoreFailure::Conflict))
    ));
    assert!(matches!(
        service
            .metadata(&owner, None, None, &agent, &first.id)
            .await,
        Err(ArtifactFixtureError::Store(ArtifactStoreFailure::Conflict))
    ));
    assert!(matches!(
        service.list(&owner, None, None, &agent, &page).await,
        Err(ArtifactFixtureError::Store(ArtifactStoreFailure::Conflict))
    ));
    assert_eq!(fixture.rows.lock().unwrap().len(), 2);
}
