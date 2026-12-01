use super::*;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::{
    SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore, WorkAuthorityProtocol,
    WORK_LEASE_SECONDS,
};
use mongodb::bson::{doc, Document};
use mongodb::options::ClientOptions;
use mongodb::Client;

async fn fail_command(admin: &Client, times: i32, data: Document) {
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": times}, "data": data,
        })
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn installing_publication_recovers_under_both_worker_modes() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    for replicas in [false, true] {
        let database = format!("cma_installing_{}", uuid::Uuid::new_v4().simple());
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(database.clone());
        let client = Client::with_options(options).unwrap();
        let store = Arc::new(
            MongoSandboxStore::open(&client, &database)
                .await
                .unwrap()
                .with_renewable_work(replicas),
        );
        let h = Harness::new(Vec::new(), 0, Duration::ZERO).await;
        let worker = |holder| {
            let mut config =
                SandboxWorkerConfig::new(holder, "test", runtime_image(), h.policy.clone())
                    .with_execution(Default::default())
                    .with_replicas(replicas);
            config.retry_delay = Duration::from_secs(1);
            SandboxWorker::new(
                SandboxWorkerDependencies {
                    store: store.clone(),
                    adapter: h.adapter.clone(),
                    credentials: h.credentials.clone(),
                    workspaces: Arc::new(WorkspaceRecorder {
                        actions: h.actions.clone(),
                    }),
                    registry: h.registry.clone(),
                    updates: DurableAgentUpdateRecorder::new(store.clone()),
                    operations: AgentOperationService::new(store.clone(), h.registry.clone()),
                },
                config,
            )
        };
        for case in ["abort", "revision", "allocation", "ack", "unknown", "death"] {
            let mut sandbox = h.create().await;
            sandbox.name = case.into();
            sandbox.work.execution = Some(Default::default());
            let id = sandbox.id.clone();
            let now = SystemTime::now();
            store
                .admit_sandbox(
                    SandboxAdmission::new(
                        sandbox,
                        SandboxAdmissionName::Allocate(case.into()),
                        10,
                        rfc3339_at(now),
                    )
                    .unwrap(),
                )
                .await
                .unwrap();
            let claim = store
                .claim_sandbox_work(
                    &id,
                    "initial",
                    rfc3339_at(now),
                    rfc3339_at(now + Duration::from_secs(1860)),
                )
                .await
                .unwrap()
                .unwrap();
            let lease = claim.work.lease.clone().unwrap();
            assert_eq!(
                claim.work.authority_protocol,
                Some(WorkAuthorityProtocol::RenewedV1)
            );
            assert!(lease.expires_at <= rfc3339_at(now + Duration::from_secs(WORK_LEASE_SECONDS)));
            assert!(!worker("successor").run_one(&id, now).await.unwrap());

            if matches!(case, "revision" | "allocation") {
                let mut changed = claim.clone();
                changed.revision += 1;
                if case == "revision" {
                    changed.name = "concurrent metadata".into();
                } else {
                    changed.lifecycle.runtime_generation_high_water = 2;
                }
                store.save_sandbox(claim.revision, changed).await.unwrap();
            }
            match case {
                "abort" => fail_command(&admin, 15, doc! {
                    "appName": &database, "failCommands": ["insert"],
                    "errorCode": 112_i32, "errorLabels": ["TransientTransactionError"],
                }).await,
                "ack" => fail_command(&admin, 6, doc! {
                    "appName": &database, "failCommands": ["commitTransaction"],
                    "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired", "errmsg": "injected commit reply loss"},
                }).await,
                "unknown" => fail_command(&admin, 6, doc! {
                    "appName": &database, "failCommands": ["commitTransaction"],
                    "errorCode": 2_i32, "errorLabels": ["UnknownTransactionCommitResult"],
                }).await,
                _ => {}
            }
            let first = if case == "death" {
                let spec = super::super::runtime_mapping::sandbox_spec(&claim, "test").unwrap();
                h.adapter
                    .provision_runtime(&layer3_adapter::RuntimeProvisionRequest::new(1, spec))
                    .await
                    .unwrap();
                None
            } else {
                Some(
                    worker("initial")
                        .run_renewable_claim_for_test(claim.clone(), now)
                        .await,
                )
            };
            admin
                .database("admin")
                .run_command(doc! {
                    "configureFailPoint": "failCommand", "mode": "off",
                })
                .await
                .unwrap();
            let row = store.get_sandbox(&id).await.unwrap().unwrap();
            if case == "allocation" {
                assert_eq!(first.unwrap(), Err(SandboxStoreError::Conflict));
                assert_eq!(row.lifecycle.runtime_generation_high_water, 2);
                assert_eq!(row.work.lease.unwrap().fence, lease.fence);
                continue;
            }
            if case == "revision" {
                assert_eq!(row.name, "concurrent metadata");
                assert_eq!(row.work.next_fence, claim.work.next_fence);
            }
            if case == "abort" {
                assert_eq!(first, Some(Ok(true)));
                assert_eq!(row.work.attempts, 1);
                assert!(row.work.lease.is_none());
                assert_eq!(row.status, SandboxStatus::Provisioning);
            }
            if case == "unknown" {
                assert!(matches!(
                    first,
                    Some(Err(SandboxStoreError::Unavailable(_)))
                ));
                assert_eq!(row.work.lease.as_ref().unwrap().fence, lease.fence);
                assert_eq!(row.work.attempts, 0);
                assert_eq!(row.status, SandboxStatus::Provisioning);
            }
            let inventory = h.adapter.runtime_inventory().await.unwrap();
            let mut matching = inventory
                .iter()
                .filter(|entry| entry.sandbox_id == id.as_str());
            let runtime = matching.next().unwrap();
            assert!(matching.next().is_none());
            if matches!(case, "abort" | "death" | "unknown") {
                let due = row
                    .work
                    .lease
                    .as_ref()
                    .map_or(&row.work.ready_at, |lease| &lease.expires_at);
                let due = SystemTime::UNIX_EPOCH
                    + Duration::from_secs(seconds_from_rfc3339(due).unwrap());
                tokio::time::sleep(due.duration_since(SystemTime::now()).unwrap_or_default()).await;
                assert!(worker("successor")
                    .run_one(&id, SystemTime::now())
                    .await
                    .unwrap());
            } else {
                assert_eq!(first, Some(Ok(true)));
            }
            let row = store.get_sandbox(&id).await.unwrap().unwrap();
            assert_eq!(row.status, SandboxStatus::Installing);
            assert_eq!(row.work.step, SandboxWorkStep::RunInstall);
            assert!(row.work.lease.is_none());
            assert_eq!(row.runtime.unwrap().runtime_id, runtime.handle.0);
            assert_eq!(row.lifecycle.runtime_generation_high_water, 1);
            if matches!(case, "abort" | "death" | "unknown") {
                assert!(row.work.next_fence > claim.work.next_fence);
            }
            assert_eq!(h.adapter.runtime_inventory().await.unwrap(), inventory);
            let events = store.sandbox_events(&id, 0, 100).await.unwrap();
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(
                        &event.kind,
                        SandboxEventKind::StatusChanged {
                            from: SandboxStatus::Provisioning,
                            to: SandboxStatus::Installing
                        }
                    ))
                    .count(),
                1,
                "{case}, replicas={replicas}"
            );
        }
        client.database(&database).drop().await.unwrap();
    }
}

#[tokio::test]
async fn cold_workspace_publication_requires_the_pinned_profile_and_receipt() {
    use crate::sandbox::worker::native_create::{ColdCreateReceipt, ColdWorkspaceSeed};
    use layer2_core::profiles::{
        content_digest, WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileRef,
        WorkspaceProfileSnapshot,
    };
    use layer2_core::sandbox::{SandboxCredentialAuthority, WorkspaceOrigin, WorkspaceStatus};
    use layer2_core::{WorkspaceId, WorkspaceProfileId};
    use layer3_adapter::wire::v4::{
        BootstrapRuntimeReceipt, BootstrapRuntimeResponse, PublishedWorkspace,
    };

    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let mut parent = harness.create().await;
    let reference = WorkspaceProfileRef {
        id: WorkspaceProfileId("wkp_workspace".into()),
        revision: 2,
    };
    parent.profile.content.workspace_profiles = vec![reference.clone()];
    parent.profile.digest = content_digest(&parent.profile.content).unwrap();
    let content = WorkspaceProfileContent {
        location: WorkspaceLocation::Directory {
            name: "workspace".into(),
        },
        name: "workspace".into(),
        setup_commands: Vec::new(),
        agent_profiles: Vec::new(),
    };
    let profile = WorkspaceProfileSnapshot {
        id: reference.id.clone(),
        revision: reference.revision,
        digest: content_digest(&content).unwrap(),
        content: content.clone(),
    };
    let at = parent.created_at.clone();
    let mut receipt = ColdCreateReceipt {
        parent,
        credential: SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: "fixture".into(),
            provider_state_version: 1,
            issued_at: at.clone(),
            expires_at: String::new(),
            grant_fingerprint: "a".repeat(64),
        },
        bootstrap: BootstrapRuntimeResponse::new(
            1,
            BootstrapRuntimeReceipt {
                rt_op_id: "fixture-bootstrap".into(),
                default_workspace: PublishedWorkspace {
                    workspace_id: "wks_original".into(),
                    name: "workspace".into(),
                    path: "/home/cma/workspace".into(),
                    resolved_commit: "b".repeat(40),
                    source_commit: None,
                },
                install_commands: Vec::new(),
            },
        ),
        workspace: ColdWorkspaceSeed {
            id: WorkspaceId("wks_original".into()),
            profile: profile.clone(),
        },
    };
    let ready = receipt.ready_workspace(&at).unwrap();
    assert_eq!(ready.id, receipt.workspace.id);
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    assert_eq!(ready.origin, WorkspaceOrigin::SandboxProfile { index: 0 });
    assert_eq!(ready.profile, profile);
    assert_eq!(ready.resolved_commit, Some("b".repeat(40)));

    receipt.workspace.profile.revision += 1;
    assert!(receipt.ready_workspace(&at).is_err());
    receipt.workspace.profile = profile;
    let published = receipt.bootstrap.receipt.default_workspace.clone();
    for (field, value) in [
        ("id", "wks_foreign"),
        ("name", "foreign"),
        ("path", "/home/cma/foreign"),
        ("commit", "invalid"),
        ("source", "unexpected"),
    ] {
        let mut changed = published.clone();
        match field {
            "id" => changed.workspace_id = value.into(),
            "name" => changed.name = value.into(),
            "path" => changed.path = value.into(),
            "commit" => changed.resolved_commit = value.into(),
            "source" => changed.source_commit = Some(value.into()),
            _ => unreachable!(),
        }
        receipt.bootstrap.receipt.default_workspace = changed;
        assert!(receipt.ready_workspace(&at).is_err(), "{field}");
    }

    let pinned = "a".repeat(40);
    let content = &mut receipt.workspace.profile.content;
    content.location = WorkspaceLocation::RepositorySnapshot {
        url: "https://github.com/fixture-owner/fixture-repository".into(),
        reference: Some(pinned.to_ascii_uppercase()),
        connection_id: None,
    };
    receipt.workspace.profile.digest = content_digest(content).unwrap();
    let mut snapshot = published;
    snapshot.source_commit = Some(pinned);
    receipt.bootstrap.receipt.default_workspace = snapshot;
    assert!(receipt.ready_workspace(&at).is_ok());
    receipt.bootstrap.receipt.default_workspace.source_commit = Some("c".repeat(40));
    assert!(receipt.ready_workspace(&at).is_err());
}

#[test]
fn cold_workspace_seed_uses_the_reserved_binding_workspace() {
    use crate::sandbox::worker::fenced_timeout::PhaseBError;
    use crate::sandbox::worker::native_create::ColdWorkspaceSeed;
    use layer2_core::profiles::{
        content_digest, WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
    };
    use layer2_core::WorkspaceId;
    use layer3_adapter::WorkspaceSource;
    let workspace_id = WorkspaceId("wks_binding_reserved".into());
    let repository = "https://github.com/fixture-owner/fixture-repository";
    let reference = "a".repeat(40);
    let content = WorkspaceProfileContent {
        location: WorkspaceLocation::RepositorySnapshot {
            url: repository.into(),
            reference: Some(reference.clone()),
            connection_id: Some("fixture-connection".into()),
        },
        name: "bound-workspace".into(),
        setup_commands: vec![],
        agent_profiles: vec![],
    };
    let seed = ColdWorkspaceSeed {
        id: workspace_id.clone(),
        profile: WorkspaceProfileSnapshot {
            id: layer2_core::WorkspaceProfileId("wkp_fixture".into()),
            revision: 1,
            digest: content_digest(&content).unwrap(),
            content,
        },
    };
    let plan = seed.plan(12).unwrap();
    assert_eq!(plan.workspace_id, workspace_id.as_str());
    assert_eq!(plan.name, "bound-workspace");
    assert_eq!(plan.clone_depth, 12);
    assert_eq!(
        plan.repository_connection_id.as_deref(),
        Some("fixture-connection")
    );
    assert_eq!(
        plan.source,
        WorkspaceSource::RepositorySnapshot {
            url: repository.into(),
            reference: Some(reference),
        }
    );
    let mut invalid = seed;
    invalid.profile.content.name.clear();
    assert!(matches!(invalid.plan(12), Err(PhaseBError::Fatal)));
}
