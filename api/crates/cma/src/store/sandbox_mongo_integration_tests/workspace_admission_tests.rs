use super::*;
use layer2_core::profiles::content_digest;
use layer2_core::profiles::PublicValueTestScanner;

fn profile_bootstrap_parent(id: &str) -> Sandbox {
    let mut parent = provisioning_sandbox(id);
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: format!("fixture-bootstrap-{id}"),
    };
    parent
}

fn provisioning_admission(mut row: Sandbox) -> SandboxAdmission {
    row.profile.digest = content_digest(&row.profile.content).unwrap();
    let name = SandboxAdmissionName::Exact(row.name.clone());
    SandboxAdmission::new(row, name, 2, NOW.into()).unwrap()
}

pub(super) async fn admit_provisioning_sandbox(store: &MongoSandboxStore, row: Sandbox) -> Sandbox {
    if store.sandbox_admission_routing().is_none() {
        store.install_sandbox_admission_routing_fixture().unwrap();
    }
    if row.profile.content.workspace_profiles.is_empty() {
        seed_fixture_default_profiles(store).await;
    }
    let request = provisioning_admission(row);
    let SandboxAdmissionResult::Created(parent) = store.admit_sandbox(request).await.unwrap()
    else {
        panic!("fixture Sandbox must be newly admitted");
    };
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    parent
}

pub(in crate::store) async fn seed_fixture_default_profiles(store: &MongoSandboxStore) {
    let profiles = MongoProfileStore::open(&store.client, &store.sandboxes.namespace().db)
        .await
        .unwrap();
    profiles
        .seed_default_profiles(
            &crate::store::DefaultProfileSpec {
                cpu_millis: 1_000,
                memory_mib: 2_048,
                agent_model: "fixture-model".into(),
                agent_effort: ThinkingEffort::High,
            },
            layer2_core::profiles::ProfileCapacityBounds {
                min_cpu_millis: 100,
                max_cpu_millis: 8_000,
                min_memory_mib: 128,
                max_memory_mib: 16_384,
            },
            &PublicValueTestScanner([]),
        )
        .await
        .unwrap();
}

pub(super) async fn publish_fixture_workspace_profile(
    client: &Client,
    database: &str,
    snapshot: &mut WorkspaceProfileSnapshot,
) {
    let store = MongoProfileStore::open(client, database).await.unwrap();
    let mut profile = workspace_service_profile(snapshot.id.as_str(), &snapshot.content.name);
    profile.draft = snapshot.content.clone();
    store
        .create_workspace_profile(profile.clone())
        .await
        .unwrap();
    let revision = store
        .publish_workspace_profile(&profile.id, 1, NOW.into())
        .await
        .unwrap();
    *snapshot = WorkspaceProfileSnapshot::from(&revision);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn sandbox_profile_workspace_origin_replays_the_existing_admission() {
    let (client, name) = database("workspace_origin").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut parent = profile_bootstrap_parent("sbx_workspace_origin");
    let mut first = workspace(&parent, "wks_origin_first", "profile-project");
    first.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    publish_fixture_workspace_profile(&client, &name, &mut first.profile).await;
    parent.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
        first.profile.id.clone(),
        first.profile.revision,
    )];
    let parent = admit_provisioning_sandbox(&store, parent).await;

    let created = store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: first.clone(),
            kind: WorkspaceAdmissionKind::SandboxProfile,
            event_at: NOW.into(),
        })
        .await
        .unwrap();
    first.id = parent
        .operation_lease()
        .unwrap()
        .effect_keys(parent.id.as_str())
        .bootstrap_workspace_id(0);
    assert_eq!(created, WorkspaceAdmissionResult::Created(first.clone()));

    let mut replay = first.clone();
    replay.id = WorkspaceId("wks_origin_replay".into());
    let replayed = store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: replay,
            kind: WorkspaceAdmissionKind::SandboxProfile,
            event_at: "2026-09-05T00:00:01Z".into(),
        })
        .await
        .unwrap();
    assert_eq!(replayed, WorkspaceAdmissionResult::Existing(first));
    assert_workspace_created_once(&store, &parent.id).await;
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn concurrent_sandbox_profile_workspace_replays_create_one_aggregate() {
    let (client, name) = database("workspace_origin_concurrent").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut parent = profile_bootstrap_parent("sbx_workspace_origin_concurrent");
    let mut template = workspace(&parent, "wks_origin_concurrent_0", "concurrent-project");
    template.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    publish_fixture_workspace_profile(&client, &name, &mut template.profile).await;
    parent.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
        template.profile.id.clone(),
        template.profile.revision,
    )];
    let parent = admit_provisioning_sandbox(&store, parent).await;

    let results = futures_util::future::join_all((0..8).map(|index| {
        let store = store.clone();
        let mut candidate = template.clone();
        candidate.id = WorkspaceId(format!("wks_origin_concurrent_{index}"));
        async move {
            store
                .admit_workspace(WorkspaceAdmission {
                    binding: None,
                    workspace: candidate,
                    kind: WorkspaceAdmissionKind::SandboxProfile,
                    event_at: NOW.into(),
                })
                .await
        }
    }))
    .await;
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, Ok(WorkspaceAdmissionResult::Created(_))))
            .count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, Ok(WorkspaceAdmissionResult::Existing(_))))
            .count(),
        7
    );
    let admitted_ids = results
        .into_iter()
        .map(|result| match result.unwrap() {
            WorkspaceAdmissionResult::Created(workspace)
            | WorkspaceAdmissionResult::Existing(workspace) => workspace.id,
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(admitted_ids.len(), 1);
    assert_eq!(
        store
            .list_workspaces(&parent.id, &Default::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    assert_workspace_created_once(&store, &parent.id).await;
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_service_records_each_mongo_profile_admission_once() {
    let (client, name) = database("workspace_service_use_count").await;
    let sandbox_store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let profile_store = Arc::new(MongoProfileStore::open(&client, &name).await.unwrap());

    let manual_profile = workspace_service_profile("wkp_mongo_manual", "manual-project");
    profile_store
        .create_workspace_profile(manual_profile.clone())
        .await
        .unwrap();
    let manual_revision = profile_store
        .publish_workspace_profile(&manual_profile.id, 1, NOW.into())
        .await
        .unwrap();
    let manual_reference =
        WorkspaceProfileRef::new(manual_revision.profile_id.clone(), manual_revision.revision);

    let automatic_profile = workspace_service_profile("wkp_mongo_automatic", "auto-project");
    profile_store
        .create_workspace_profile(automatic_profile.clone())
        .await
        .unwrap();
    let automatic_revision = profile_store
        .publish_workspace_profile(&automatic_profile.id, 1, NOW.into())
        .await
        .unwrap();
    let automatic_reference = WorkspaceProfileRef::new(
        automatic_revision.profile_id.clone(),
        automatic_revision.revision,
    );

    let mut manual_parent = sandbox("sbx_workspace_service_manual");
    manual_parent.name = "workspace-service-manual".into();
    sandbox_store
        .create_sandbox(manual_parent.clone())
        .await
        .unwrap();
    let mut automatic_parent = profile_bootstrap_parent("sbx_workspace_service_automatic");
    automatic_parent.name = "workspace-service-automatic".into();
    automatic_parent.profile.content.workspace_profiles = vec![automatic_reference.clone()];
    let automatic_parent = admit_provisioning_sandbox(&sandbox_store, automatic_parent).await;

    let service = WorkspaceService::new(sandbox_store.clone(), profile_store.clone());
    let owner = Caller::new(
        SubjectId("owner".into()),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    service
        .create(
            &owner,
            &manual_parent.id,
            CreateWorkspace {
                profile: manual_reference.clone(),
                confirmed_digest: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        service
            .create(
                &owner,
                &manual_parent.id,
                CreateWorkspace {
                    profile: manual_reference.clone(),
                    confirmed_digest: None,
                },
            )
            .await
            .unwrap_err(),
        WorkspaceServiceError::NameConflict
    );
    assert_eq!(
        profile_store
            .workspace_profile(&manual_reference.id)
            .await
            .unwrap()
            .unwrap()
            .uses_count,
        1
    );

    let automatic = futures_util::future::join_all(
        (0..8)
            .map(|_| service.create_profile_workspace(&automatic_parent, &automatic_reference, 0)),
    )
    .await;
    let ids = automatic
        .into_iter()
        .map(|result| result.unwrap().id)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 1);
    assert_eq!(
        profile_store
            .workspace_profile(&automatic_reference.id)
            .await
            .unwrap()
            .unwrap()
            .uses_count,
        1
    );
    assert_eq!(
        sandbox_store
            .list_workspaces(&automatic_parent.id, &Default::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn sandbox_profile_workspace_rejects_a_forged_durable_slot_reference() {
    let (client, name) = database("workspace_origin_forged").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut parent = profile_bootstrap_parent("sbx_workspace_origin_forged");
    let mut expected = workspace(&parent, "wks_origin_expected", "expected-project").profile;
    expected.id = WorkspaceProfileId("wkp_expected".into());
    publish_fixture_workspace_profile(&client, &name, &mut expected).await;
    parent.profile.content.workspace_profiles =
        vec![WorkspaceProfileRef::new(expected.id, expected.revision)];
    let parent = admit_provisioning_sandbox(&store, parent).await;

    let mut forged = workspace(&parent, "wks_origin_forged", "forged-project");
    forged.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    assert_eq!(
        store
            .admit_workspace(WorkspaceAdmission {
                binding: None,
                workspace: forged,
                kind: WorkspaceAdmissionKind::SandboxProfile,
                event_at: NOW.into(),
            })
            .await
            .unwrap_err(),
        SandboxStoreError::WorkspaceOriginConflict
    );
    assert!(store
        .list_workspaces(&parent.id, &Default::default())
        .await
        .unwrap()
        .items
        .is_empty());
    let events = store.sandbox_events(&parent.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, SandboxEventKind::Created);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn durable_parent_slot_change_rejects_an_obsolete_workspace_replay() {
    let (client, name) = database("workspace_origin_changed").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut stale_parent = profile_bootstrap_parent("sbx_workspace_origin_changed");
    let mut first = workspace(&stale_parent, "wks_origin_obsolete", "obsolete-project");
    first.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    publish_fixture_workspace_profile(&client, &name, &mut first.profile).await;
    stale_parent.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
        first.profile.id.clone(),
        first.profile.revision,
    )];
    let stale_parent = admit_provisioning_sandbox(&store, stale_parent).await;
    assert!(matches!(
        store
            .admit_workspace(WorkspaceAdmission {
                binding: None,
                workspace: first.clone(),
                kind: WorkspaceAdmissionKind::SandboxProfile,
                event_at: NOW.into(),
            })
            .await
            .unwrap(),
        WorkspaceAdmissionResult::Created(_)
    ));

    first.id = stale_parent
        .operation_lease()
        .unwrap()
        .effect_keys(stale_parent.id.as_str())
        .bootstrap_workspace_id(0);
    let mut durable_parent = stale_parent.clone();
    let mut replacement_profile =
        workspace(&durable_parent, "wks_replacement", "replacement-project").profile;
    replacement_profile.id = WorkspaceProfileId("wkp_replacement".into());
    publish_fixture_workspace_profile(&client, &name, &mut replacement_profile).await;
    durable_parent.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
        replacement_profile.id,
        replacement_profile.revision,
    )];
    let replacement = provisioning_admission(durable_parent);
    let mut durable_parent = replacement.sandbox;
    durable_parent.revision += 1;
    // Simulate a recovered parent snapshot with a different admitted slot and valid metadata.
    let replacement = crate::store::sandboxes::admitted_sandbox_document(
        &durable_parent,
        2,
        &replacement.name,
        &replacement.admission_fingerprint,
    )
    .unwrap();
    let installed = store
        .sandboxes
        .update_one(
            doc! { "_id": durable_parent.id.as_str(), "revision": 1_i64, "last_seq": 2_i64 },
            doc! { "$set": {
                "record": replacement.get_document("record").unwrap(),
                "revision": replacement.get_i64("revision").unwrap(),
                "admission_fingerprint": replacement.get_str("admission_fingerprint").unwrap(),
            } },
        )
        .await
        .unwrap();
    assert_eq!(installed.modified_count, 1);

    let mut replay = first.clone();
    replay.id = WorkspaceId("wks_origin_obsolete_replay".into());
    assert_eq!(
        store
            .admit_workspace(WorkspaceAdmission {
                binding: None,
                workspace: replay,
                kind: WorkspaceAdmissionKind::SandboxProfile,
                event_at: "2026-09-05T00:00:01Z".into(),
            })
            .await
            .unwrap_err(),
        SandboxStoreError::WorkspaceOriginConflict
    );
    let reader = MongoSandboxStore::open(&client, &name).await.unwrap();
    let workspaces = reader
        .list_workspaces(&stale_parent.id, &Default::default())
        .await
        .unwrap();
    assert_eq!(workspaces.items, vec![first.clone()]);
    assert!(workspaces.next.is_none());
    let events = reader
        .sandbox_events(&stale_parent.id, 0, 10)
        .await
        .unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].kind, SandboxEventKind::Created);
    assert_eq!(
        events[1].kind,
        SandboxEventKind::WorkspaceCreated {
            workspace_id: first.id,
        }
    );
    assert_eq!(
        reader.get_sandbox(&stale_parent.id).await.unwrap(),
        Some(durable_parent)
    );
    client.database(&name).drop().await.unwrap();
}

async fn assert_workspace_created_once(store: &MongoSandboxStore, parent: &SandboxId) {
    let events = store.sandbox_events(parent, 0, 10).await.unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].kind, SandboxEventKind::Created);
    assert!(matches!(
        events[1].kind,
        SandboxEventKind::WorkspaceCreated { .. }
    ));
}
