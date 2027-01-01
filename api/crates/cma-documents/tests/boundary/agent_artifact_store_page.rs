use cma_documents::agent_artifact_store_page::{artifact_store_page, artifact_store_row_matches};
use cma_documents::agent_artifact_store_page::ArtifactStorePage;

#[test]
fn storage_page_carries_the_original_cursor_and_lookahead() {
    let first = artifact_store_page(1, None);
    assert_eq!((first.take, first.cursor), (2, None));
    let last = artifact_store_page(50, Some("art_a"));
    assert_eq!((last.take, last.cursor), (51, Some("art_a")));
    let maximum = artifact_store_page(u16::MAX, Some("art_z"));
    assert_eq!((maximum.take, maximum.cursor), (65536, Some("art_z")));
}

#[test]
fn storage_page_excludes_other_bindings_and_repeated_cursors() {
    assert!(artifact_store_row_matches(true, "art_b", None));
    assert!(artifact_store_row_matches(true, "art_b", Some("art_a")));
    assert!(!artifact_store_row_matches(true, "art_a", Some("art_b")));
    assert!(!artifact_store_row_matches(true, "art_a", Some("art_a")));
    assert!(!artifact_store_row_matches(false, "art_b", Some("art_a")));
    assert!(!artifact_store_row_matches(false, "art_b", None));
}

#[test]
fn retained_artifact_table_returns_only_the_requested_binding_and_lookahead() {
    use cma_documents::agent_artifacts::{
        artifact_from_table, artifact_metadata_from_table, artifact_page_from_table,
        AgentArtifactMetadata, ArtifactAudit, ArtifactAuditFields, ArtifactBinding,
        ArtifactStoreFailure, StoredAgentArtifact,
    };
    use cma_types::{
        resource_access::{ResourceActor, ResourceCapability, ResourceOwner, ResourceTarget},
        AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId,
    };
    use std::collections::HashMap;

    #[derive(Clone)]
    struct Audit {
        target: ResourceTarget,
        owner: ResourceOwner,
        actor: ResourceActor,
        sandbox: SandboxId,
        capability: ResourceCapability,
    }

    impl ArtifactAudit for Audit {
        type Error = ArtifactStoreFailure;

        fn fields(&self) -> ArtifactAuditFields<'_> {
            ArtifactAuditFields {
                target: &self.target,
                owner: &self.owner,
                actor: &self.actor,
                sandbox_id: &self.sandbox,
                sandbox_created_at: "2026-01-01T00:00:00Z",
                capability: self.capability,
                captured_at: "2026-01-01T00:00:00Z",
            }
        }

        fn validate(&self) -> Result<(), Self::Error> {
            Ok(())
        }
    }

    let subject = SubjectId::new("fixture");
    let binding = ArtifactBinding {
        sandbox_id: SandboxId("sandbox".into()),
        sandbox_created_at: "2026-01-01T00:00:00Z".into(),
        workspace_id: WorkspaceId("workspace".into()),
        workspace_created_at: "2026-01-01T00:00:00Z".into(),
        worktree_id: WorktreeId("worktree".into()),
        worktree_identity_sha256: "worktree-identity".into(),
        agent_id: AgentId("agent".into()),
        agent_created_at: "2026-01-01T00:00:00Z".into(),
        owner: ResourceOwner::Person {
            subject: subject.clone(),
        },
    };
    let audit = Audit {
        target: ResourceTarget::Agent {
            agent_id: binding.agent_id.clone(),
        },
        owner: binding.owner.clone(),
        actor: ResourceActor::Human { subject },
        sandbox: binding.sandbox_id.clone(),
        capability: ResourceCapability::ManageSharing,
    };
    let mut different = binding.clone();
    different.agent_created_at = "2026-01-02T00:00:00Z".into();
    let mut organization = binding.clone();
    organization.owner = ResourceOwner::Organization {
        subject: SubjectId::new("fixture"),
    };
    let mut rows: HashMap<_, _> = [
        ("art_f", &binding),
        ("art_c", &binding),
        ("art_b", &different),
        ("art_a", &binding),
        ("art_ab", &organization),
        ("art_d", &binding),
    ]
    .into_iter()
    .map(|(id, binding)| {
        (
            id.to_owned(),
            StoredAgentArtifact {
                metadata: AgentArtifactMetadata {
                    id: id.into(),
                    agent_id: binding.agent_id.clone(),
                    name: "report.txt".into(),
                    media_type: "text/plain".into(),
                    size_bytes: 7,
                    sha256: "fixture-digest".into(),
                    created_at: "2026-01-01T00:00:00Z".into(),
                },
                binding: binding.clone(),
                content_base64: "retained bytes".into(),
                authorization: audit.clone(),
            },
        )
    })
    .collect();
    let page = artifact_page_from_table(&rows, &binding, artifact_store_page(1, Some("art_a")));
    let ids: Vec<_> = page.iter().map(|row| row.metadata.id.as_str()).collect();
    assert_eq!(ids, ["art_c", "art_d"]);
    assert!(artifact_metadata_from_table(&rows, &binding, "art_b").is_none());
    assert!(artifact_from_table(&rows, &binding, "art_b").is_none());
    assert!(artifact_metadata_from_table(&rows, &binding, "art_ab").is_none());
    assert!(artifact_from_table(&rows, &binding, "art_ab").is_none());
    assert_eq!(
        artifact_from_table(&rows, &different, "art_b")
            .unwrap()
            .content_base64,
        "retained bytes"
    );

    let mut exact = rows["art_a"].clone();
    exact.metadata.id =
        "art_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into();
    exact.metadata.size_bytes = 1;
    exact.metadata.sha256 =
        "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881".into();
    exact.content_base64 = "eA==".into();
    assert_eq!(exact.metadata_record().validate(), Ok(()));
    assert_eq!(exact.content().unwrap(), b"x");
    let mut wrong_capability = exact.clone();
    wrong_capability.authorization.capability = ResourceCapability::ManageBridge;
    assert_eq!(
        wrong_capability.metadata_record().validate(),
        Err(ArtifactStoreFailure::Corrupt)
    );
    assert_eq!(wrong_capability.content(), Err(ArtifactStoreFailure::Corrupt));
    exact.authorization.owner = organization.owner;
    assert_eq!(
        exact.metadata_record().validate(),
        Err(ArtifactStoreFailure::Corrupt)
    );
    assert_eq!(exact.content(), Err(ArtifactStoreFailure::Corrupt));

    let mut first_alias = rows["art_c"].clone();
    first_alias.metadata.name = "first alias".into();
    let mut second_alias = rows["art_c"].clone();
    second_alias.metadata.name = "second alias".into();
    rows.insert("alias-one".into(), first_alias);
    rows.insert("alias-two".into(), second_alias);
    rows.get_mut("art_f").unwrap().metadata.id = "art_é".into();

    let equal_id_order: Vec<_> = rows
        .values()
        .filter(|row| row.metadata.id == "art_c")
        .map(|row| row.metadata.name.as_str())
        .collect();
    let page = artifact_page_from_table(&rows, &binding, artifact_store_page(4, Some("art_a")));
    let ids: Vec<_> = page.iter().map(|row| row.metadata.id.as_str()).collect();
    assert_eq!(ids, ["art_c", "art_c", "art_c", "art_d", "art_é"]);
    let ties: Vec<_> = page[..3].iter().map(|row| row.metadata.name.as_str()).collect();
    assert_eq!(ties, equal_id_order);
    assert!(artifact_page_from_table(&rows, &binding, ArtifactStorePage { take: 0, cursor: None }).is_empty());
    assert!(artifact_page_from_table(&rows, &binding, artifact_store_page(1, Some("art_é"))).is_empty());
}
