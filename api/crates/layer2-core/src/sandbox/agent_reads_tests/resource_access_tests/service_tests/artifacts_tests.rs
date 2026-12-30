use super::*;
use crate::sandbox::agent_artifacts::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};

fn body(name: &str) -> PublishAgentArtifact {
    PublishAgentArtifact {
        name: name.into(),
        media_type: "text/plain".into(),
        content_base64: STANDARD.encode("approved report\n"),
    }
}
fn page() -> ArtifactPageRequest {
    ArtifactPageRequest {
        limit: 1,
        cursor: None,
    }
}

#[tokio::test]
async fn stored_artifact_views_bind_each_audit_field_and_the_download_bytes() {
    let (store, _, access, selector) = setup(Reply::Role(OrganizationRole::Viewer)).await;
    let service = AgentArtifactService::new(store.clone(), Arc::new(access));
    let owner = context("owner");
    let id = AgentId("agent".into());
    let metadata = service
        .publish(&owner.caller, None, None, &id, "stored", body("report.txt"))
        .await
        .unwrap();
    let snapshot = store
        .resource_access_snapshot(&selector.target())
        .await
        .unwrap();
    let binding = ArtifactBinding::from_snapshot(&snapshot).unwrap();
    let remove: [fn(&mut ResourceLineage); 3] = [
        |lineage| lineage.agent = None,
        |lineage| lineage.workspace = None,
        |lineage| lineage.worktree = None,
    ];
    for remove in remove {
        let mut incomplete = snapshot.clone();
        remove(&mut incomplete.lineage);
        assert_eq!(
            ArtifactBinding::from_snapshot(&incomplete),
            Err(ResourceAccessStoreError::Corrupt)
        );
    }
    let stored = store
        .agent_artifact(&binding, &metadata.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.metadata_record().validate(), Ok(()));
    assert_eq!(stored.content().unwrap(), b"approved report\n");

    let changes: [fn(&mut StoredAgentArtifact); 6] = [
        |row| {
            row.authorization.target = ResourceTarget::Agent {
                agent_id: AgentId("other".into()),
            }
        },
        |row| {
            row.authorization.owner = ResourceOwner::Person {
                subject: SubjectId::new("other"),
            }
        },
        |row| row.authorization.sandbox_id = crate::SandboxId("other".into()),
        |row| row.authorization.sandbox_created_at = "2030-01-01T00:00:00Z".into(),
        |row| {
            row.authorization.capability = ResourceCapability::ViewArtifacts;
            row.authorization.observations[0].capabilities =
                vec![ResourceCapability::ViewArtifacts];
        },
        |row| row.authorization.captured_at = "2030-01-01T00:00:00Z".into(),
    ];
    for change in changes {
        let mut row = stored.clone();
        change(&mut row);
        assert_eq!(row.authorization.validate(), Ok(()));
        assert_eq!(
            row.metadata_record().validate(),
            Err(ResourceAccessStoreError::Corrupt)
        );
        assert_eq!(row.content(), Err(ResourceAccessStoreError::Corrupt));
    }

    let mut tampered = stored;
    tampered.content_base64 = STANDARD.encode(b"tampered report\n");
    assert_eq!(tampered.metadata_record().validate(), Ok(()));
    assert_eq!(tampered.content(), Err(ResourceAccessStoreError::Corrupt));
}

#[tokio::test]
async fn malformed_artifact_requests_keep_the_resource_store_error() {
    let (store, _, access, _) = setup(Reply::Role(OrganizationRole::Viewer)).await;
    let service = AgentArtifactService::new(store, Arc::new(access));
    let owner = context("owner");
    let id = AgentId("agent".into());

    assert!(matches!(
        service
            .publish(
                &owner.caller,
                Some(&owner),
                None,
                &id,
                "valid-key",
                body("dir/file.txt"),
            )
            .await,
        Err(ResourceAccessError::Store(
            ResourceAccessStoreError::Invalid
        ))
    ));

    let invalid_page = ArtifactPageRequest {
        limit: 1,
        cursor: Some("art_".into()),
    };
    assert!(matches!(
        service
            .list(&owner.caller, Some(&owner), None, &id, &invalid_page)
            .await,
        Err(ResourceAccessError::Store(
            ResourceAccessStoreError::Invalid
        ))
    ));
}

#[tokio::test]
async fn artifact_page_refuses_a_repeated_lookahead() {
    let (store, _, access, _) = setup(Reply::Role(OrganizationRole::Viewer)).await;
    let service =
        AgentArtifactService::new(Arc::new(RepeatedArtifactLookahead(store)), Arc::new(access));
    let owner = context("owner");
    let id = AgentId("agent".into());
    service
        .publish(&owner.caller, None, None, &id, "stored", body("report.txt"))
        .await
        .unwrap();

    assert!(matches!(
        service.list(&owner.caller, None, None, &id, &page()).await,
        Err(ResourceAccessError::Store(
            ResourceAccessStoreError::Corrupt
        ))
    ));
}

struct RepeatedArtifactLookahead(Arc<InMemorySandboxStore>);

#[async_trait::async_trait]
impl AgentArtifactStore<ResourceAccessService> for RepeatedArtifactLookahead {
    async fn publish_artifact(
        &self,
        request: &ArtifactPublication,
    ) -> Result<StoredAgentArtifact, ResourceAccessError> {
        self.0.publish_artifact(request).await
    }

    async fn agent_artifacts(
        &self,
        binding: &ArtifactBinding,
        page: &ArtifactPageRequest,
    ) -> Result<Vec<StoredAgentArtifactMetadata>, ResourceAccessStoreError> {
        let mut rows = self.0.agent_artifacts(binding, page).await?;
        rows.push(rows[0].clone());
        Ok(rows)
    }

    async fn agent_artifact(
        &self,
        binding: &ArtifactBinding,
        id: &str,
    ) -> Result<Option<StoredAgentArtifact>, ResourceAccessStoreError> {
        self.0.agent_artifact(binding, id).await
    }
}

#[tokio::test]
async fn approved_artifacts_are_immutable_narrow_and_preserve_retained_resources() {
    let (store, authority, access, selector) = setup(Reply::Role(OrganizationRole::Viewer)).await;
    let access = Arc::new(access);
    let service = AgentArtifactService::new(store.clone(), access.clone());
    let owner = context("owner");
    let recipient = context("recipient");
    let id = AgentId("agent".into());
    let before = store
        .resource_access_snapshot(&selector.target())
        .await
        .unwrap();
    let logs = store.agent_log(&id, 0, 200).await.unwrap();
    let first = service
        .publish(
            &owner.caller,
            Some(&owner),
            None,
            &id,
            "one",
            body("report.txt"),
        )
        .await
        .unwrap();
    assert_eq!(
        service
            .publish(
                &owner.caller,
                Some(&owner),
                None,
                &id,
                "one",
                body("report.txt")
            )
            .await
            .unwrap(),
        first
    );
    assert!(matches!(
        service
            .publish(
                &owner.caller,
                Some(&owner),
                None,
                &id,
                "one",
                body("different.txt")
            )
            .await,
        Err(ResourceAccessError::Store(
            ResourceAccessStoreError::IdempotencyConflict
        ))
    ));
    assert!(service
        .read(
            &recipient.caller,
            Some(&recipient),
            Some("request-credential"),
            &id,
            &first.id
        )
        .await
        .is_err());
    let share = access
        .change_share(
            &owner,
            Some("request-credential"),
            create(&selector, "grant"),
        )
        .await
        .unwrap()
        .share;
    let decision = access
        .authorize(
            &recipient,
            Some("request-credential"),
            &selector.target(),
            ResourceCapability::ViewArtifacts,
            AccessPurpose::Read,
        )
        .await
        .unwrap();
    assert!(!decision.decision.allows(ResourceCapability::ViewFiles));
    assert!(matches!(
        service
            .publish(
                &recipient.caller,
                Some(&recipient),
                Some("request-credential"),
                &id,
                "recipient",
                body("intrusion.txt")
            )
            .await,
        Err(ResourceAccessError::Access(AccessError::Forbidden))
    ));
    let second = service
        .publish(
            &owner.caller,
            None,
            None,
            &id,
            "legacy",
            body("older caller.txt"),
        )
        .await
        .unwrap();
    let one = service
        .list(
            &recipient.caller,
            Some(&recipient),
            Some("request-credential"),
            &id,
            &page(),
        )
        .await
        .unwrap();
    let (earlier, later) = if first.id < second.id {
        (&first, &second)
    } else {
        (&second, &first)
    };
    assert_eq!(one.items.as_slice(), std::slice::from_ref(earlier));
    assert_eq!(one.next.as_deref(), Some(earlier.id.as_str()));
    let two = service
        .list(
            &recipient.caller,
            Some(&recipient),
            Some("request-credential"),
            &id,
            &ArtifactPageRequest {
                cursor: one.next.clone(),
                ..page()
            },
        )
        .await
        .unwrap();
    assert_eq!(two.items.as_slice(), std::slice::from_ref(later));
    assert!(one.items[0].id < two.items[0].id);
    assert_ne!(one.items, two.items);
    assert!(two.next.is_none());
    assert_eq!(
        service
            .read(
                &recipient.caller,
                Some(&recipient),
                Some("request-credential"),
                &id,
                &first.id
            )
            .await
            .unwrap()
            .1,
        b"approved report\n"
    );
    assert!(service
        .read(&recipient.caller, None, None, &id, &first.id)
        .await
        .is_err());
    insert_hierarchy(
        &store,
        "sibling",
        "sibling-tree",
        "workspace",
        "sandbox",
        "owner",
        AgentStatus::Starting,
    )
    .await;
    let sibling_id = AgentId("sibling".into());
    let sibling = service
        .publish(
            &owner.caller,
            Some(&owner),
            None,
            &sibling_id,
            "sibling",
            body("sibling.txt"),
        )
        .await
        .unwrap();
    assert!(service
        .list(
            &recipient.caller,
            Some(&recipient),
            Some("request-credential"),
            &sibling_id,
            &page()
        )
        .await
        .is_err());
    assert!(service
        .read(
            &recipient.caller,
            Some(&recipient),
            Some("request-credential"),
            &sibling_id,
            &sibling.id
        )
        .await
        .is_err());
    assert!(service
        .read(
            &recipient.caller,
            Some(&recipient),
            Some("request-credential"),
            &id,
            &sibling.id
        )
        .await
        .is_err());
    let stored = store
        .agent_artifact(&ArtifactBinding::from_snapshot(&before).unwrap(), &first.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.authorization.actor, owner.actor);
    assert_eq!(
        stored.authorization.owner,
        ResourceOwner::Person {
            subject: owner.caller.subject.clone()
        }
    );
    *authority.reply.lock().unwrap() = Reply::Missing;
    assert!(service
        .list(
            &recipient.caller,
            Some(&recipient),
            Some("request-credential"),
            &id,
            &page()
        )
        .await
        .is_err());
    *authority.reply.lock().unwrap() = Reply::Outage;
    assert!(matches!(
        service
            .read(
                &recipient.caller,
                Some(&recipient),
                Some("request-credential"),
                &id,
                &first.id
            )
            .await,
        Err(ResourceAccessError::Membership(
            MembershipError::Unavailable
        ))
    ));
    access
        .change_share(&owner, None, revoke(&selector, &share))
        .await
        .unwrap();
    assert!(service
        .read(
            &recipient.caller,
            Some(&recipient),
            Some("request-credential"),
            &id,
            &second.id
        )
        .await
        .is_err());
    assert_eq!(
        service
            .read(&owner.caller, None, None, &id, &first.id)
            .await
            .unwrap()
            .0,
        first
    );
    assert_eq!(
        store
            .resource_access_snapshot(&selector.target())
            .await
            .unwrap()
            .lineage,
        before.lineage
    );
    assert_eq!(store.agent_log(&id, 0, 200).await.unwrap(), logs);
}

struct BufferedArtifacts {
    store: Arc<InMemorySandboxStore>,
    entered: Arc<tokio::sync::Notify>,
    resume: Arc<tokio::sync::Notify>,
    gate_publish: bool,
    gate_read: bool,
}
#[async_trait::async_trait]
impl AgentArtifactStore<ResourceAccessService> for BufferedArtifacts {
    async fn publish_artifact(
        &self,
        request: &ArtifactPublication,
    ) -> Result<StoredAgentArtifact, ResourceAccessError> {
        if self.gate_publish {
            self.entered.notify_one();
            self.resume.notified().await;
        }
        self.store.publish_artifact(request).await
    }
    async fn agent_artifacts(
        &self,
        binding: &ArtifactBinding,
        page: &ArtifactPageRequest,
    ) -> Result<Vec<StoredAgentArtifactMetadata>, ResourceAccessStoreError> {
        let result = self.store.agent_artifacts(binding, page).await?;
        self.entered.notify_one();
        self.resume.notified().await;
        Ok(result)
    }
    async fn agent_artifact(
        &self,
        binding: &ArtifactBinding,
        id: &str,
    ) -> Result<Option<StoredAgentArtifact>, ResourceAccessStoreError> {
        let result = self.store.agent_artifact(binding, id).await?;
        if self.gate_read {
            self.entered.notify_one();
            self.resume.notified().await;
        }
        Ok(result)
    }
}

#[path = "artifacts_tests/authorization.rs"]
mod authorization;
#[path = "artifacts_tests/capacity.rs"]
mod capacity;
