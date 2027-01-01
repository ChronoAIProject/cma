use super::*;
use crate::resource_access::ResourceActor;
use crate::sandbox::lifecycle::MajorOpKind;
use crate::sandbox::lifecycle_tests::lease;
use crate::sandbox::store::AgentProvenanceStore;

#[tokio::test]
async fn lifecycle_replay_keeps_one_agent_worktree_log_and_original_api_actor() {
    let (service, store, profiles, reference) = setup(
        SandboxStatus::Active,
        WorkspaceStatus::Ready,
        1,
        "owner",
        ProfileVisibility::Private,
    )
    .await;
    let owner = crate::Caller::new(
        SubjectId::new("owner"),
        crate::Authorization::new([Capability::UseOwnSandboxes, Capability::CreateSandbox]),
    );
    let actor = ResourceActor::Api {
        subject: owner.subject.clone(),
        delegation_id: Some("verified-original-grant".into()),
    };
    let input = request(
        reference.clone(),
        AgentOrigin::Lifecycle {
            operation_id: "lifecycle-one".into(),
        },
    );
    let workspace_id = workspace(WorkspaceStatus::Ready).id;
    assert!(matches!(
        service.create(&owner, &workspace_id, input.clone()).await,
        Err(AgentServiceError::InvalidRequest(_))
    ));
    let (left, right) = tokio::join!(
        service.create_for_lifecycle(&owner, Some(&actor), &workspace_id, input.clone()),
        service.create_for_lifecycle(&owner, Some(&actor), &workspace_id, input.clone())
    );
    let original = left.unwrap();
    assert_eq!(original, right.unwrap());
    assert_eq!(
        original
            .conversation
            .first_message
            .as_ref()
            .unwrap()
            .purpose,
        Some(FirstMessagePurpose::Setup)
    );
    let reopened = AgentService::new(
        store.clone(),
        profiles.clone(),
        TestAgentRuntimeRegistry::new(false),
        agent_capabilities(),
    );
    assert_eq!(
        reopened
            .create_for_lifecycle(&owner, Some(&actor), &workspace_id, input.clone())
            .await
            .unwrap(),
        original
    );
    assert_eq!(
        store
            .list_worktrees(&workspace_id, &Default::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    assert_eq!(store.agent_log(&original.id, 0, 20).await.unwrap().len(), 1);
    assert_eq!(uses(&profiles, &reference.id).await, 1);
    let provenance = store
        .agent_provenance_snapshot(&original.id)
        .await
        .unwrap()
        .creation_provenance(&original.id)
        .unwrap();
    assert_eq!(provenance.created_by, Some(actor.clone()));
    assert_eq!(provenance.creation_origin, AgentCreationOrigin::Manual);
    assert_eq!(provenance.provisioning_origin, input.origin);
    let mut changed = input.clone();
    changed.title = Some("Different intent".into());
    assert!(matches!(
        reopened
            .create_for_lifecycle(&owner, Some(&actor), &workspace_id, changed)
            .await,
        Err(AgentServiceError::CreationConflict)
    ));
    let foreign_actor = ResourceActor::Human {
        subject: SubjectId::new("another-owner"),
    };
    assert!(matches!(
        reopened
            .create_for_lifecycle(&owner, Some(&foreign_actor), &workspace_id, input)
            .await,
        Err(AgentServiceError::Forbidden)
    ));
}

#[tokio::test]
async fn existing_workspace_lifecycle_requires_owner_use_without_new_sandbox_capability() {
    let (service, store, _, reference) = setup(
        SandboxStatus::Active,
        WorkspaceStatus::Ready,
        2,
        "owner",
        ProfileVisibility::Private,
    )
    .await;
    let owner = crate::Caller::new(
        SubjectId::new("owner"),
        crate::Authorization::new([Capability::UseOwnSandboxes]),
    );
    let actor = ResourceActor::Human {
        subject: owner.subject.clone(),
    };
    let workspace_id = workspace(WorkspaceStatus::Ready).id;
    let (selected, parent) = service
        .authorize_lifecycle_workspace(&owner, Some(&actor), &workspace_id)
        .await
        .unwrap();
    let input = request(
        reference,
        AgentOrigin::Lifecycle {
            operation_id: "existing-context".into(),
        },
    );
    let created = service
        .create_for_lifecycle(&owner, Some(&actor), &workspace_id, input.clone())
        .await
        .unwrap();
    assert_eq!(created.workspace_id, selected.id);
    assert_eq!(created.sandbox_id, parent.id);
    assert_eq!(
        service
            .create_for_lifecycle(&owner, Some(&actor), &workspace_id, input)
            .await
            .unwrap()
            .id,
        created.id
    );
    assert_eq!(
        store
            .list_worktrees(&workspace_id, &Default::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    let foreign = crate::Caller::new(
        SubjectId::new("reader"),
        crate::Authorization::new([Capability::UseOwnSandboxes, Capability::ReadAllSandboxes]),
    );
    assert!(matches!(
        service
            .authorize_lifecycle_workspace(&foreign, None, &workspace_id)
            .await,
        Err(AgentServiceError::WorkspaceNotFound)
    ));
    let no_use = crate::Caller::new(
        owner.subject.clone(),
        crate::Authorization::new([Capability::CreateSandbox]),
    );
    assert!(matches!(
        service
            .authorize_lifecycle_workspace(&no_use, None, &workspace_id)
            .await,
        Err(AgentServiceError::Forbidden)
    ));
    let mut parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let revision = parent.revision;
    let at = crate::now_rfc3339();
    let custody = lease(
        parent.operation_lease(),
        "retire-agent-service-parent",
        MajorOpKind::RetireSandbox,
        &at,
    );
    parent.begin_retirement(at, custody).unwrap();
    store.save_sandbox(revision, parent).await.unwrap();
    assert!(matches!(
        service
            .authorize_lifecycle_workspace(&owner, None, &workspace_id)
            .await,
        Err(AgentServiceError::SandboxNotReady)
    ));
}

#[tokio::test]
async fn lifecycle_admission_stores_one_canonical_title_and_replays_the_exact_name() {
    for (name, stored) in [
        ("【测试】", "测试"),
        ("(draft)", "draft"),
        ("\"a\"", "a"),
        ("★ a", "a"),
        ("# a", "a"),
        ("clean", "clean"),
        ("🦀", "🦀"),
    ] {
        let (service, store, _, reference) = setup(
            SandboxStatus::Active,
            WorkspaceStatus::Ready,
            1,
            "owner",
            ProfileVisibility::Private,
        )
        .await;
        let owner = caller("owner", true);
        let actor = ResourceActor::Human {
            subject: owner.subject.clone(),
        };
        let id = workspace(WorkspaceStatus::Ready).id;
        let mut input = request(
            reference,
            AgentOrigin::Lifecycle {
                operation_id: "named".into(),
            },
        );
        input.title = Some(name.into());
        let created = service
            .create_for_lifecycle(&owner, Some(&actor), &id, input.clone())
            .await
            .unwrap();
        let agent = store.get_agent(&created.id).await.unwrap().unwrap();
        assert_eq!(agent.title.as_deref(), Some(stored));
        AgentTitle::new(agent.title.clone().unwrap()).unwrap();
        let preferences = &agent.conversation.preferences;
        assert_eq!(preferences.revision, 0);
        assert_eq!(
            preferences.title.as_deref(),
            (name != stored).then_some(name)
        );
        assert_eq!(preferences.is_empty(), name == stored);
        preferences.validate().unwrap();
        assert_eq!(
            service
                .create_for_lifecycle(&owner, Some(&actor), &id, input.clone())
                .await
                .unwrap(),
            created
        );
        assert_eq!(
            store
                .list_worktrees(&id, &Default::default())
                .await
                .unwrap()
                .items
                .len(),
            1
        );
        if name != stored {
            // The previous writer passed this raw name to the very same reader.
            assert_eq!(AgentTitle::new(name), Err(AgentTitleError::NotSanitized));
            input.title = Some(stored.into());
            assert!(matches!(
                service
                    .create_for_lifecycle(&owner, Some(&actor), &id, input)
                    .await,
                Err(AgentServiceError::CreationConflict)
            ));
        }
    }
}

#[tokio::test]
async fn admission_permits_only_the_initial_preference_produced_for_this_title_and_origin() {
    let (service, store, _, reference) = setup(
        SandboxStatus::Active,
        WorkspaceStatus::Ready,
        1,
        "owner",
        ProfileVisibility::Private,
    )
    .await;
    let owner = caller("owner", true);
    let id = workspace(WorkspaceStatus::Ready).id;
    let mut input = request(reference, AgentOrigin::Manual);
    input.first_message = None;
    input.title = Some("★".into());
    assert!(matches!(service.create(&owner, &id, input.clone()).await,
        Err(AgentServiceError::InvalidRequest(reason)) if reason.contains("decorative symbols")));
    assert!(store
        .list_worktrees(&id, &Default::default())
        .await
        .unwrap()
        .items
        .is_empty());

    input.title = Some("【测试】".into());
    let agent = service.create(&owner, &id, input).await.unwrap();
    let tree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let validate = |agent: &Agent| {
        agent.validate_for_admission_with_title(&tree, |name| {
            super::super::AgentTitle::sanitize(name).map(|title| title.as_str().to_owned())
        })
    };
    validate(&agent).unwrap();
    for (title, revision) in [
        (None, 1),
        (Some("【测试】"), 1),
        (Some("测试"), 0),
        (Some("【another】"), 0),
        (Some(" 【测试】"), 0),
        (Some("【测试】\n"), 0),
        (Some("★"), 0),
        (Some(""), 0),
    ] {
        let mut invalid = agent.clone();
        invalid.conversation.preferences = AgentPreferences {
            title: title.map(str::to_owned),
            revision,
        };
        assert!(validate(&invalid).is_err());
    }
    let mut too_long = agent.clone();
    too_long.conversation.preferences.title =
        Some(format!("{}测试{}", "(".repeat(32), ")".repeat(32)));
    assert!(validate(&too_long).is_err());
    for stored in [None, Some("【测试】"), Some("other")] {
        let mut invalid = agent.clone();
        invalid.title = stored.map(str::to_owned);
        assert!(validate(&invalid).is_err());
    }
    for origin in [
        AgentOrigin::Trigger {
            trigger_id: "test".into(),
            launch_id: "launch".into(),
        },
        AgentOrigin::WorkspaceProfile { index: 0 },
    ] {
        let mut invalid = agent.clone();
        invalid.origin = origin;
        assert!(validate(&invalid).is_err());
    }
}
