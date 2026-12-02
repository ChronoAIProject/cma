use super::*;

fn admit_profile_create(parent: &mut Sandbox) {
    use crate::sandbox::lifecycle::ActiveOpLease;
    use crate::sandbox::store::WorkspaceAdmissionKind;

    let now_ms = i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
    let lease = ActiveOpLease::successor(
        parent.operation_lease(),
        format!("create:{}", parent.id),
        MajorOpKind::ProvisionSandbox,
        "fixture-member".into(),
        now_ms,
    )
    .unwrap();
    parent.hydrate_operation_lease(Some(lease));
    if parent.origin == SandboxOrigin::Manual {
        parent.runtime = Some(RuntimeBinding {
            runtime_id: format!("fixture-runtime:{}", parent.id),
            runtime_version: "fixture-image".into(),
            provision_generation: Some(1),
            boot_id: None,
            bound_at: NOW.into(),
        });
        parent.lifecycle.runtime_generation_high_water = 1;
    }
    parent.validate().unwrap();
    assert!(WorkspaceAdmissionKind::SandboxProfile.accepts(parent));
}

#[tokio::test]
async fn automatic_admission_never_prompts_and_concurrent_replays_record_once() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let reference = publish(
        &profiles,
        profile(
            "wkp_automatic",
            "publisher",
            "automatic-project",
            ProfileVisibility::Private,
            vec!["cargo fetch".into()],
        ),
    )
    .await;
    let store = Arc::new(InMemorySandboxStore::default());
    let mut parent = sandbox(
        "sbx_automatic",
        SandboxStatus::Provisioning,
        vec![reference.clone()],
        4,
    );
    admit_profile_create(&mut parent);
    store.create_sandbox(parent.clone()).await.unwrap();
    let service = WorkspaceService::new(store.clone(), profiles.clone());

    let mut tasks = Vec::new();
    for _ in 0..8 {
        let service = service.clone();
        let parent = parent.clone();
        let reference = reference.clone();
        tasks.push(tokio::spawn(async move {
            service
                .create_profile_workspace(&parent, &reference, 0)
                .await
                .unwrap()
        }));
    }
    let mut admitted = Vec::new();
    for task in tasks {
        admitted.push(task.await.unwrap());
    }
    assert!(admitted
        .iter()
        .all(|workspace| workspace.id == admitted[0].id));
    assert_eq!(use_count(&profiles, &reference.id).await, 1);
    assert_eq!(
        store
            .list_workspaces(&parent.id, &Default::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );

    let replayed = service
        .create_profile_workspace(&parent, &reference, 0)
        .await
        .unwrap();
    assert_eq!(replayed.id, admitted[0].id);
    assert_eq!(use_count(&profiles, &reference.id).await, 1);
}

#[tokio::test]
async fn corrupt_aggregate_revision_or_content_fails_before_admission_or_use() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let reference = publish(
        &profiles,
        profile(
            "wkp_corrupt",
            "consumer",
            "corrupt-project",
            ProfileVisibility::Private,
            Vec::new(),
        ),
    )
    .await;

    for (index, corruption) in [
        ProfileCorruption::AggregateId,
        ProfileCorruption::RevisionProfileId,
        ProfileCorruption::RevisionNumber,
        ProfileCorruption::RevisionDigest,
        ProfileCorruption::RevisionContent,
    ]
    .into_iter()
    .enumerate()
    {
        let store = Arc::new(InMemorySandboxStore::default());
        let parent = sandbox(
            &format!("sbx_corrupt_{index}"),
            SandboxStatus::Active,
            Vec::new(),
            4,
        );
        store.create_sandbox(parent.clone()).await.unwrap();
        let profile_store: Arc<dyn WorkspaceProfileStore> = Arc::new(CorruptingWorkspaceProfiles {
            inner: profiles.clone(),
            corruption,
        });
        let recorder = Arc::new(RecordingUseRecorder {
            calls: Mutex::new(Vec::new()),
            fail: false,
        });
        let profile_uses: Arc<dyn ProfileUseRecorder> = recorder.clone();
        let service =
            WorkspaceService::with_dependencies(store.clone(), profile_store, profile_uses);

        assert!(matches!(
            service
                .create(
                    &caller("consumer"),
                    &parent.id,
                    request(reference.clone(), None),
                )
                .await,
            Err(WorkspaceServiceError::Corrupt(_))
        ));
        assert!(matches!(
            service
                .create_for_launch(
                    &launch_caller("consumer", Capability::LaunchTriggers),
                    Capability::LaunchTriggers,
                    &parent.id,
                    request(reference.clone(), None),
                    format!("lch_corrupt_{index}"),
                )
                .await,
            Err(WorkspaceServiceError::Corrupt(_))
        ));
        assert!(recorder.calls().is_empty(), "corruption: {corruption:?}");
        assert!(store
            .list_workspaces(&parent.id, &Default::default())
            .await
            .unwrap()
            .items
            .is_empty());
    }
}

#[tokio::test]
async fn recorder_failure_is_best_effort_after_successful_admission() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let reference = publish(
        &profiles,
        profile(
            "wkp_recorder_failure",
            "consumer",
            "recorder-project",
            ProfileVisibility::Private,
            Vec::new(),
        ),
    )
    .await;
    let store = Arc::new(InMemorySandboxStore::default());
    let parent = sandbox("sbx_recorder_failure", SandboxStatus::Active, Vec::new(), 4);
    store.create_sandbox(parent.clone()).await.unwrap();
    let profile_store: Arc<dyn WorkspaceProfileStore> = profiles.clone();
    let recorder = Arc::new(RecordingUseRecorder::failing());
    let profile_uses: Arc<dyn ProfileUseRecorder> = recorder.clone();
    let service = WorkspaceService::with_dependencies(store, profile_store, profile_uses);

    let admitted = service
        .create(
            &caller("consumer"),
            &parent.id,
            request(reference.clone(), None),
        )
        .await
        .unwrap();
    assert_eq!(admitted.profile.id, reference.id);
    assert_eq!(
        recorder.calls(),
        vec![MarketplaceLocator::Workspace(reference.id.clone())]
    );
    assert_eq!(use_count(&profiles, &reference.id).await, 0);
}

#[tokio::test]
async fn name_and_limit_failures_do_not_record_an_additional_use() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let first = publish(
        &profiles,
        profile(
            "wkp_limit_first",
            "consumer",
            "first-project",
            ProfileVisibility::Private,
            Vec::new(),
        ),
    )
    .await;
    let second = publish(
        &profiles,
        profile(
            "wkp_limit_second",
            "consumer",
            "second-project",
            ProfileVisibility::Private,
            Vec::new(),
        ),
    )
    .await;
    let store = Arc::new(InMemorySandboxStore::default());
    let parent = sandbox("sbx_limit", SandboxStatus::Active, Vec::new(), 1);
    store.create_sandbox(parent.clone()).await.unwrap();
    let service = WorkspaceService::new(store, profiles.clone());
    let consumer = caller("consumer");

    service
        .create(&consumer, &parent.id, request(first.clone(), None))
        .await
        .unwrap();
    assert_eq!(
        service
            .create(&consumer, &parent.id, request(first.clone(), None))
            .await
            .unwrap_err(),
        WorkspaceServiceError::NameConflict
    );
    assert_eq!(use_count(&profiles, &first.id).await, 1);

    assert_eq!(
        service
            .create(&consumer, &parent.id, request(second.clone(), None))
            .await
            .unwrap_err(),
        WorkspaceServiceError::LimitReached { limit: 1, live: 1 }
    );
    assert_eq!(use_count(&profiles, &second.id).await, 0);
}

#[tokio::test]
async fn caller_snapshot_cannot_authorize_a_different_durable_parent_slot() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let durable = publish(
        &profiles,
        profile(
            "wkp_durable",
            "consumer",
            "durable-project",
            ProfileVisibility::Private,
            Vec::new(),
        ),
    )
    .await;
    let stale = publish(
        &profiles,
        profile(
            "wkp_stale",
            "consumer",
            "stale-project",
            ProfileVisibility::Private,
            Vec::new(),
        ),
    )
    .await;
    let store = Arc::new(InMemorySandboxStore::default());
    let mut durable_parent = sandbox(
        "sbx_stale_parent",
        SandboxStatus::Provisioning,
        vec![durable],
        4,
    );
    admit_profile_create(&mut durable_parent);
    store.create_sandbox(durable_parent.clone()).await.unwrap();
    let mut caller_snapshot = durable_parent.clone();
    caller_snapshot.profile.content.workspace_profiles = vec![stale.clone()];
    let service = WorkspaceService::new(store.clone(), profiles.clone());

    assert_eq!(
        service
            .create_profile_workspace(&caller_snapshot, &stale, 0)
            .await
            .unwrap_err(),
        WorkspaceServiceError::OriginConflict
    );
    assert_eq!(use_count(&profiles, &stale.id).await, 0);
    assert!(store
        .list_workspaces(&durable_parent.id, &Default::default())
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn durable_slot_change_rejects_an_obsolete_existing_replay() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let obsolete = publish(
        &profiles,
        profile(
            "wkp_obsolete",
            "consumer",
            "obsolete-project",
            ProfileVisibility::Private,
            Vec::new(),
        ),
    )
    .await;
    let current = publish(
        &profiles,
        profile(
            "wkp_current",
            "consumer",
            "current-project",
            ProfileVisibility::Private,
            Vec::new(),
        ),
    )
    .await;
    let store = Arc::new(InMemorySandboxStore::default());
    let mut stale_parent = sandbox(
        "sbx_changed_parent",
        SandboxStatus::Provisioning,
        vec![obsolete.clone()],
        4,
    );
    admit_profile_create(&mut stale_parent);
    store.create_sandbox(stale_parent.clone()).await.unwrap();
    let service = WorkspaceService::new(store.clone(), profiles.clone());
    let first = service
        .create_profile_workspace(&stale_parent, &obsolete, 0)
        .await
        .unwrap();
    assert_eq!(use_count(&profiles, &obsolete.id).await, 1);

    let mut durable_parent = stale_parent.clone();
    durable_parent.profile.content.workspace_profiles = vec![current];
    durable_parent.revision += 1;
    store.save_sandbox(1, durable_parent).await.unwrap();

    assert_eq!(
        service
            .create_profile_workspace(&stale_parent, &obsolete, 0)
            .await
            .unwrap_err(),
        WorkspaceServiceError::OriginConflict
    );
    assert_eq!(use_count(&profiles, &obsolete.id).await, 1);
    assert_eq!(
        store
            .list_workspaces(&stale_parent.id, &Default::default())
            .await
            .unwrap()
            .items,
        vec![first]
    );
}

#[tokio::test]
async fn qualified_public_source_profile_is_bound_to_its_original_lifecycle() {
    use crate::sandbox::store::{
        SandboxAdmission, SandboxAdmissionName, SandboxAdmissionResult, SandboxAdmissionStore,
    };
    let profiles = Arc::new(InMemoryProfileStore::default());
    let store = Arc::new(InMemorySandboxStore::default());
    let mut public = profile(
        "wkp_public_source",
        "consumer",
        "workspace",
        ProfileVisibility::Private,
        Vec::new(),
    );
    public.draft.location = WorkspaceLocation::PublicRepositorySnapshot {
        url: "https://github.com/example/project".into(),
        commit: "a".repeat(40),
        operation_id: "original-operation".into(),
    };
    let reference = publish(&profiles, public).await;
    let mut original = sandbox(
        "sbx_public_source",
        SandboxStatus::Provisioning,
        vec![reference.clone()],
        4,
    );
    original.origin = SandboxOrigin::Lifecycle {
        operation_id: "original-operation".into(),
    };
    original.profile.content.runtime_image = Some(format!(
        "registry.example/runtime@sha256:{}",
        "a".repeat(64)
    ));
    let mut other = sandbox(
        "sbx_other_source",
        SandboxStatus::Active,
        vec![reference.clone()],
        4,
    );
    other.origin = SandboxOrigin::Lifecycle {
        operation_id: "different-operation".into(),
    };
    other.profile.content.runtime_image = Some(format!(
        "registry.example/runtime@sha256:{}",
        "b".repeat(64)
    ));
    original.profile.digest = content_digest(&original.profile.content).unwrap();
    other.profile.digest = content_digest(&other.profile.content).unwrap();
    admit_profile_create(&mut original);
    other.status = SandboxStatus::Provisioning;
    let admit = |parent: Sandbox| {
        let name = SandboxAdmissionName::Exact(parent.name.clone());
        SandboxAdmission::new(parent, name, 8, NOW.into()).unwrap()
    };
    let SandboxAdmissionResult::Created(original) =
        store.admit_sandbox(admit(original)).await.unwrap()
    else {
        panic!("expected the original lifecycle allocation");
    };
    let SandboxAdmissionResult::Created(mut other) =
        store.admit_sandbox(admit(other)).await.unwrap()
    else {
        panic!("expected a separate lifecycle allocation");
    };
    other.revision += 1;
    other.status = SandboxStatus::Active;
    store.save_sandbox(1, other.clone()).await.unwrap();
    let service = WorkspaceService::new(store.clone(), profiles);
    let accepted = service
        .create_profile_workspace(&original, &reference, 0)
        .await
        .unwrap();
    let replay = service
        .create_profile_workspace(&original, &reference, 0)
        .await
        .unwrap();
    assert_eq!(accepted.id, replay.id);
    assert!(matches!(
        accepted.source,
        WorkspaceSource::PublicRepositorySnapshot { .. }
    ));
    assert!(matches!(
        service
            .create_profile_workspace(&other, &reference, 0)
            .await,
        Err(WorkspaceServiceError::InvalidProfile(_))
    ));
    assert!(matches!(
        service
            .create(
                &caller("consumer"),
                &other.id,
                CreateWorkspace {
                    profile: reference,
                    confirmed_digest: None
                }
            )
            .await,
        Err(WorkspaceServiceError::InvalidProfile(_))
    ));
}
