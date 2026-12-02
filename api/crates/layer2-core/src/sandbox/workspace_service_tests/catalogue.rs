use super::*;

#[tokio::test]
async fn manual_admission_requires_the_current_digest_and_records_use_once() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let reference = publish(
        &profiles,
        profile(
            "wkp_manual_trust",
            "publisher",
            "manual-project",
            ProfileVisibility::Public,
            vec!["cargo fetch".into()],
        ),
    )
    .await;
    let expected_digest = digest(&profiles, &reference).await;
    let store = Arc::new(InMemorySandboxStore::default());
    let parent = sandbox("sbx_manual_trust", SandboxStatus::Active, Vec::new(), 4);
    store.create_sandbox(parent.clone()).await.unwrap();
    let service = WorkspaceService::new(store.clone(), profiles.clone());
    let consumer = caller("consumer");

    for confirmed_digest in [None, Some("stale-digest".into())] {
        assert_eq!(
            service
                .create(
                    &consumer,
                    &parent.id,
                    request(reference.clone(), confirmed_digest),
                )
                .await
                .unwrap_err(),
            WorkspaceServiceError::TrustConfirmationRequired {
                digest: expected_digest.clone(),
            }
        );
    }
    assert_eq!(use_count(&profiles, &reference.id).await, 0);

    let workspace = service
        .create(
            &consumer,
            &parent.id,
            request(reference.clone(), Some(expected_digest)),
        )
        .await
        .unwrap();
    assert_eq!(workspace.profile.id, reference.id);
    assert_eq!(use_count(&profiles, &reference.id).await, 1);

    assert_eq!(
        service
            .create(&consumer, &parent.id, request(reference.clone(), None))
            .await
            .unwrap_err(),
        WorkspaceServiceError::TrustConfirmationRequired {
            digest: workspace.profile.digest,
        }
    );
    assert_eq!(use_count(&profiles, &reference.id).await, 1);
}

#[tokio::test]
async fn inline_admission_does_not_read_or_record_a_workspace_profile() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let store = Arc::new(InMemorySandboxStore::default());
    let parent = sandbox("sbx_inline_workspace", SandboxStatus::Active, Vec::new(), 4);
    store.create_sandbox(parent.clone()).await.unwrap();
    let service = WorkspaceService::new(store, profiles.clone());

    let workspace = service
        .create_inline(
            &caller("consumer"),
            &parent.id,
            CreateInlineWorkspace {
                source: InlineWorkspaceSource::GitRepository {
                    url: "https://github.com/ChronoAIProject/cma".into(),
                    reference: Some("develop".into()),
                },
                name: None,
            },
        )
        .await
        .unwrap();

    assert!(workspace.profile.id.as_str().starts_with("wkp_"));
    assert_eq!(workspace.profile.revision, 1);
    assert_eq!(workspace.name, "cma");
    assert_eq!(
        workspace.source,
        WorkspaceSource::GitRepository {
            url: "https://github.com/ChronoAIProject/cma".into(),
            reference: Some("develop".into()),
        }
    );
    assert_eq!(
        profiles
            .list_workspace_profiles(None, false, &ProfilePageRequest::default())
            .await
            .unwrap()
            .items
            .len(),
        0
    );
}

#[tokio::test]
async fn paused_manual_creation_checks_trust_before_durable_revival() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let reference = publish(
        &profiles,
        profile(
            "wkp_paused_create",
            "publisher",
            "paused-project",
            ProfileVisibility::Public,
            vec!["mkdir -p local".into()],
        ),
    )
    .await;
    let expected_digest = digest(&profiles, &reference).await;
    let store = Arc::new(InMemorySandboxStore::default());
    let mut parent = sandbox("sbx_paused_create", SandboxStatus::Paused, Vec::new(), 4);
    parent.lifecycle.home = Some(Box::new(
        super::lifecycle_test_support::retained_launch_home(&parent.id),
    ));
    parent.lifecycle.runtime_generation_high_water = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    let service = WorkspaceService::new(store.clone(), profiles);
    assert!(matches!(
        service
            .create(
                &caller("consumer"),
                &parent.id,
                request(reference.clone(), None)
            )
            .await,
        Err(WorkspaceServiceError::TrustConfirmationRequired { .. })
    ));
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    assert_eq!(
        service
            .create(
                &caller("other-owner"),
                &parent.id,
                request(reference.clone(), Some(expected_digest.clone()))
            )
            .await
            .unwrap_err(),
        WorkspaceServiceError::NotFound
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    let workspace = service
        .create(
            &caller("consumer"),
            &parent.id,
            request(reference, Some(expected_digest)),
        )
        .await
        .unwrap();
    assert_eq!(workspace.status, WorkspaceStatus::Preparing);
    let reviving = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    let lease = reviving.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(lease.op_fence, 1);
    assert!(reviving.retained_home_recovery().is_some());
    let events = store.sandbox_events(&parent.id, 0, 3).await.unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(
        events[0].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Paused,
            to: SandboxStatus::Reviving,
        }
    );
    assert_eq!(
        events[1].kind,
        SandboxEventKind::WorkspaceCreated {
            workspace_id: workspace.id,
        }
    );
}

#[tokio::test]
async fn launch_admission_replays_by_origin_and_rejects_changed_input() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let reference = publish(
        &profiles,
        profile(
            "wkp_launch_origin",
            "consumer",
            "launch-origin",
            ProfileVisibility::Private,
            Vec::new(),
        ),
    )
    .await;
    let changed = publish(
        &profiles,
        profile(
            "wkp_launch_origin_changed",
            "consumer",
            "changed-origin",
            ProfileVisibility::Private,
            Vec::new(),
        ),
    )
    .await;
    let store = Arc::new(InMemorySandboxStore::default());
    let parent = sandbox("sbx_launch_origin", SandboxStatus::Active, Vec::new(), 4);
    store.create_sandbox(parent.clone()).await.unwrap();
    let service = WorkspaceService::new(store.clone(), profiles.clone());
    let creator = launch_caller("consumer", Capability::CreateSandbox);

    assert_eq!(
        service
            .create_for_launch(
                &caller("consumer"),
                Capability::LaunchTriggers,
                &parent.id,
                request(reference.clone(), None),
                "lch_unauthorized".into(),
            )
            .await,
        Err(WorkspaceServiceError::Forbidden)
    );
    assert_eq!(
        service
            .create_for_launch(
                &caller("consumer"),
                Capability::UseOwnSandboxes,
                &parent.id,
                request(reference.clone(), None),
                "lch_invalid_lane".into(),
            )
            .await,
        Err(WorkspaceServiceError::Forbidden)
    );
    assert_eq!(
        service
            .create_for_launch(
                &launch_caller("other", Capability::LaunchTriggers),
                Capability::LaunchTriggers,
                &parent.id,
                request(reference.clone(), None),
                "lch_wrong_owner".into(),
            )
            .await,
        Err(WorkspaceServiceError::NotFound)
    );

    let first = service
        .create_for_launch(
            &creator,
            Capability::CreateSandbox,
            &parent.id,
            request(reference.clone(), None),
            "lch_stable_origin".into(),
        )
        .await
        .unwrap();
    let profile_store: Arc<dyn WorkspaceProfileStore> = Arc::new(CorruptingWorkspaceProfiles {
        inner: profiles.clone(),
        corruption: ProfileCorruption::AggregateId,
    });
    let profile_uses: Arc<dyn ProfileUseRecorder> = profiles.clone();
    let replay_service = WorkspaceService::with_dependencies(store, profile_store, profile_uses);
    let replay = replay_service
        .create_for_launch(
            &creator,
            Capability::CreateSandbox,
            &parent.id,
            request(reference.clone(), None),
            "lch_stable_origin".into(),
        )
        .await
        .unwrap();
    assert_eq!(replay, first);
    assert_eq!(
        first.origin,
        WorkspaceOrigin::Trigger {
            launch_id: "lch_stable_origin".into()
        }
    );
    assert_eq!(use_count(&profiles, &reference.id).await, 1);

    assert_eq!(
        service
            .create_for_launch(
                &creator,
                Capability::CreateSandbox,
                &parent.id,
                request(changed, None),
                "lch_stable_origin".into(),
            )
            .await,
        Err(WorkspaceServiceError::OriginConflict)
    );
    assert_eq!(
        service
            .create_for_launch(
                &creator,
                Capability::CreateSandbox,
                &parent.id,
                request(reference, None),
                "invalid\norigin".into(),
            )
            .await,
        Err(WorkspaceServiceError::InvalidOrigin)
    );
}

#[tokio::test]
async fn frozen_launch_revision_survives_profile_retirement_with_exact_trust() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let reference = publish(
        &profiles,
        profile(
            "wkp_frozen_launch",
            "publisher",
            "frozen-launch",
            ProfileVisibility::Public,
            vec!["cargo fetch".into()],
        ),
    )
    .await;
    let expected_digest = digest(&profiles, &reference).await;
    profiles
        .retire_workspace_profile(&reference.id, &SubjectId::new("publisher"), NOW.into())
        .await
        .unwrap();
    let store = Arc::new(InMemorySandboxStore::default());
    let parent = sandbox("sbx_frozen_launch", SandboxStatus::Active, Vec::new(), 4);
    store.create_sandbox(parent.clone()).await.unwrap();
    let service = WorkspaceService::new(store, profiles.clone());

    assert_eq!(
        service
            .create(
                &caller("consumer"),
                &parent.id,
                request(reference.clone(), Some(expected_digest.clone())),
            )
            .await,
        Err(WorkspaceServiceError::ProfileNotFound)
    );
    let visitor = launch_caller("consumer", Capability::LaunchTriggers);
    assert_eq!(
        service
            .create_for_launch(
                &visitor,
                Capability::LaunchTriggers,
                &parent.id,
                request(reference.clone(), Some("wrong".into())),
                "lch_frozen".into(),
            )
            .await,
        Err(WorkspaceServiceError::TrustConfirmationRequired {
            digest: expected_digest.clone()
        })
    );
    let created = service
        .create_for_launch(
            &visitor,
            Capability::LaunchTriggers,
            &parent.id,
            request(reference.clone(), Some(expected_digest.clone())),
            "lch_frozen".into(),
        )
        .await
        .unwrap();
    let replay = service
        .create_for_launch(
            &visitor,
            Capability::LaunchTriggers,
            &parent.id,
            request(reference.clone(), Some(expected_digest)),
            "lch_frozen".into(),
        )
        .await
        .unwrap();
    assert_eq!(replay, created);
    assert_eq!(use_count(&profiles, &reference.id).await, 1);
}
