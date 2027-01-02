use super::native_pool_tests::NATIVE_POOL_FIXTURE_IMAGE;
use super::*;
use crate::sandbox::credential::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::{DefaultProfileSpec, MongoProfileStore, MongoSandboxStore};
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::profiles::PublicValueTestScanner;
use layer2_core::profiles::ThinkingEffort;
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};
use layer2_core::sandbox::{SandboxCredentialSource, SandboxHome};
use layer3_adapter::{HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeStore};
use mongodb::bson::{doc, DateTime, Document};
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

struct PublicationHome(HomeVolumeAttachment);

#[async_trait::async_trait]
impl HomeVolumeStore for PublicationHome {
    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(vec![self.0.clone()])
    }
    async fn prepare(&self, _: &HomeVolumeRequest) -> layer3_adapter::Result<HomeVolumeReceipt> {
        panic!("the admitted storage receipt must be reused")
    }
    async fn verify(&self, observed: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        assert_eq!(&self.0, observed);
        Ok(())
    }
    async fn remove(
        &self,
        _: &HomeVolumeRequest,
        _: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        panic!("publication recovery must retain the original storage")
    }
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
fn installing_publication_recovers_under_both_worker_modes() {
    crate::dependency_test_support::on_test_stack(|| async {
        recover_installing_publication().await;
    });
}

async fn recover_installing_publication() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    for replicas in [false, true] {
        let database = format!("cma_installing_{}", uuid::Uuid::new_v4().simple());
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(database.clone());
        let client = Client::with_options(options).unwrap();
        let db = client.database(&database);
        let profiles = MongoProfileStore::open(&client, &database).await.unwrap();
        profiles
            .seed_default_profiles(
                &DefaultProfileSpec {
                    cpu_millis: 1_000,
                    memory_mib: 1_024,
                    agent_model: "fixture-model".into(),
                    agent_effort: ThinkingEffort::High,
                },
                ProfileCapacityBounds {
                    min_cpu_millis: 100,
                    max_cpu_millis: 8_000,
                    min_memory_mib: 128,
                    max_memory_mib: 16_384,
                },
                &PublicValueTestScanner([]),
            )
            .await
            .unwrap();
        let store = Arc::new(
            MongoSandboxStore::open(&client, &database)
                .await
                .unwrap()
                .with_renewable_work(replicas),
        );
        store.install_sandbox_admission_routing_fixture().unwrap();
        let custody = store.create_credential_custody_fixture().await;
        let sandboxes = db.collection::<Document>("sandboxes");
        let workspaces = db.collection::<Document>("workspaces");

        for case in ["abort", "revision", "allocation", "ack", "unknown", "death"] {
            let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
            let mut sandbox = harness.create().await;
            sandbox.owner = SubjectId::new(format!("fixture-{case}"));
            let key =
                ProvidedCredential::new("nyx_fixture_supplied_0000000000000001".into()).unwrap();
            sandbox.credential.source = SandboxCredentialSource::Provided {
                key_sha256: key.sha256(),
            };
            let material = ManagedSandboxCredentials::provided_material(
                &sandbox.id,
                &sandbox.owner,
                &[],
                &key,
            )
            .unwrap();
            custody.insert(material).await.unwrap();
            sandbox.name = case.into();
            sandbox.work.execution = Some(Default::default());
            if case == "death" {
                super::execution_tests::seed_cold_workspace_profiles(&profiles, &mut sandbox).await;
            }
            let id = sandbox.id.clone();
            let at = layer2_core::now_rfc3339();
            let bucket = layer2_core::sandbox_shard_id(id.as_str());
            store
                .admit_sandbox(
                    SandboxAdmission::new(
                        sandbox,
                        SandboxAdmissionName::Allocate(case.into()),
                        10,
                        at.clone(),
                    )
                    .unwrap(),
                )
                .await
                .unwrap();
            let mut ctx = store
                .read_admitted_sandbox_operation(&id, bucket)
                .await
                .unwrap()
                .unwrap();
            let original_fence = ctx.lease.op_fence;
            assert_eq!(original_fence, 1);
            assert_eq!(
                store.begin_cold_create_allocation(&ctx).await.unwrap(),
                TransitionOutcome::Applied,
            );
            let mut parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
            let mut home = SandboxHome::reserve(&id, home_tests::home_policy()).unwrap();
            home.request.scope = Some(
                layer3_adapter::HomeVolumeScope::from_authority(
                    "fixture-storage",
                    &["fixture-controller"],
                )
                .unwrap(),
            );
            home.bind(HomeVolumeReceipt {
                volume_id: home.request.volume_id.clone(),
                request_sha256: home.request.computed_sha256(),
                storage_reference: "fixture-home".into(),
                storage_generation: "original-generation".into(),
                native_authority: None,
            })
            .unwrap();
            let attachment = home.attachment().unwrap();
            parent.lifecycle.home = Some(Box::new(home));
            let revision = parent.revision;
            parent.revision += 1;
            assert_eq!(
                store
                    .save_cold_create_progress(&ctx, revision, &parent)
                    .await
                    .unwrap(),
                TransitionOutcome::Applied,
            );

            let adapter = Arc::new(
                CodexAdapter::with_backend(harness.backend.clone(), CodexSandboxSpec::default())
                    .with_home_volumes(Arc::new(PublicationHome(attachment))),
            );
            let worker = |holder| {
                SandboxWorker::new(
                    SandboxWorkerDependencies {
                        store: store.clone(),
                        adapter: adapter.clone(),
                        credentials: harness.credentials.clone(),
                        workspaces: Arc::new(WorkspaceRecorder {
                            actions: harness.actions.clone(),
                        }),
                        registry: harness.registry.clone(),
                    },
                    SandboxWorkerConfig::new(
                        holder,
                        "test",
                        NATIVE_POOL_FIXTURE_IMAGE,
                        harness.policy.clone(),
                    )
                    .with_replicas(replicas),
                )
            };
            let initial = worker("initial");
            let receipt = initial
                .execute_cold_create_in_fixture_scope(&store, None, &custody, &ctx)
                .await
                .unwrap();
            let inventory = adapter.runtime_inventory().await.unwrap();
            let [runtime] = inventory.as_slice() else {
                panic!("expected one runtime");
            };
            let original_key = receipt.bootstrap.receipt.rt_op_id.clone();
            let sandbox_filter = doc! {"_id": id.as_str()};
            let workspace_filter = doc! {"sandbox_id": id.as_str()};
            assert_eq!(
                workspaces
                    .count_documents(workspace_filter.clone())
                    .await
                    .unwrap(),
                0
            );

            if case == "revision" {
                sandboxes.update_one(sandbox_filter.clone(), doc! {
                    "$set": {"name": "concurrent metadata", "record.name": "concurrent metadata"},
                    "$inc": {"revision": 1_i64, "record.revision": 1_i64},
                }).await.unwrap();
            } else if case == "allocation" {
                sandboxes.update_one(sandbox_filter.clone(), doc! {
                    "$set": {"runtime_generation": 2_i64, "record.lifecycle.runtime_generation_high_water": 2_i64},
                }).await.unwrap();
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
            let result = if case == "death" {
                // A receipt of another operation is refused before anything is read or written.
                let mut foreign = receipt;
                foreign.bootstrap.receipt.rt_op_id.push_str("-foreign");
                assert_eq!(
                    store.commit_cold_create(&ctx, &custody, foreign, &at).await,
                    Err(SandboxStoreError::Conflict)
                );
                None
            } else {
                Some(store.commit_cold_create(&ctx, &custody, receipt, &at).await)
            };
            admin
                .database("admin")
                .run_command(doc! {
                    "configureFailPoint": "failCommand", "mode": "off",
                })
                .await
                .unwrap();

            let current = store.get_sandbox(&id).await.unwrap().unwrap();
            match case {
                "allocation" => {
                    assert!(matches!(
                        result,
                        Some(Ok(Confirmed::Superseded) | Err(SandboxStoreError::Conflict))
                    ));
                    assert_eq!(current.status, SandboxStatus::Provisioning);
                    assert_eq!(current.lifecycle.runtime_generation_high_water, 2);
                    assert_eq!(
                        workspaces.count_documents(workspace_filter).await.unwrap(),
                        0
                    );
                    continue;
                }
                "revision" => {
                    assert!(matches!(result, Some(Err(SandboxStoreError::Conflict))));
                    assert_eq!(current.name, "concurrent metadata");
                }
                "abort" | "unknown" => assert!(matches!(
                    result,
                    Some(Err(SandboxStoreError::Unavailable(_)))
                )),
                "ack" => assert!(matches!(
                    result,
                    Some(Ok(Confirmed::Applied(()) | Confirmed::Replayed(())))
                )),
                "death" => assert!(result.is_none()),
                _ => unreachable!(),
            }
            drop(initial);

            if case != "ack" {
                assert_eq!(current.status, SandboxStatus::Provisioning);
                assert_eq!(
                    workspaces
                        .count_documents(workspace_filter.clone())
                        .await
                        .unwrap(),
                    0
                );
                if case != "revision" {
                    // Expire the recorded lease without changing the operation deadline.
                    let expired = DateTime::now().timestamp_millis();
                    sandboxes
                        .update_one(
                            sandbox_filter,
                            doc! {
                                "$set": {"op_lease.lease_until_ms": expired},
                            },
                        )
                        .await
                        .unwrap();
                    ctx.lease.lease_until_ms = expired;
                    let Confirmed::Applied(successor) = store
                        .sandbox_phases("provisioning")
                        .claim_expired_operation(&ctx, "fixture-replacement", 2)
                        .await
                        .unwrap()
                    else {
                        panic!("expected replacement authority");
                    };
                    assert!(successor.lease.op_fence > original_fence);
                    ctx = successor;
                }
                let replacement = worker("replacement");
                let replay = replacement
                    .execute_cold_create_in_fixture_scope(&store, None, &custody, &ctx)
                    .await
                    .unwrap();
                assert_eq!(replay.bootstrap.receipt.rt_op_id, original_key);
                let later_receipt = if case == "death" {
                    Some(
                        replacement
                            .execute_cold_create_in_fixture_scope(&store, None, &custody, &ctx)
                            .await
                            .unwrap(),
                    )
                } else {
                    None
                };
                assert_eq!(
                    store
                        .commit_cold_create(&ctx, &custody, replay, &at)
                        .await
                        .unwrap(),
                    Confirmed::Applied(())
                );
                if let Some(receipt) = later_receipt {
                    super::execution_tests::assert_cold_create_replay(
                        &client, &database, &ctx, receipt, &at,
                    )
                    .await;
                }
            }
            let active = store.get_sandbox(&id).await.unwrap().unwrap();
            assert_eq!(active.status, SandboxStatus::Active);
            assert_eq!(active.runtime.unwrap().runtime_id, runtime.handle.0);
            assert_eq!(active.lifecycle.runtime_generation_high_water, 1);
            assert_eq!(adapter.runtime_inventory().await.unwrap(), inventory);
            assert_eq!(
                workspaces.count_documents(workspace_filter).await.unwrap(),
                if case == "death" { 2 } else { 1 }
            );
            let events = store.sandbox_events(&id, 0, 100).await.unwrap();
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(
                        &event.kind,
                        SandboxEventKind::StatusChanged {
                            from: SandboxStatus::Provisioning,
                            to: SandboxStatus::Active
                        }
                    ))
                    .count(),
                1,
                "{case}, replicas={replicas}",
            );
        }
        // Real admission upserts the owner's admission row; the prepared
        // fixture claims its parent directly. The rollback terminal fences
        // that row, so seed it as admission would have.
        client
            .database(&format!("{database}_prepared_true"))
            .collection::<Document>("sandbox_admissions")
            .update_one(
                doc! {"_id": "owner"},
                doc! {
                    "$inc": {"fence": 1_i64},
                    "$setOnInsert": {"document_schema_version": 1_i64},
                },
            )
            .upsert(true)
            .await
            .unwrap();
        super::native_pool_tests::assert_prepared_terminal_transactions(&client, &database).await;
        db.drop().await.unwrap();
    }
}

#[tokio::test]
async fn cold_workspace_publication_requires_the_pinned_profile_and_receipt() {
    use crate::sandbox::worker::native_create::ColdCreateReceipt;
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
    let mut receipt = ColdCreateReceipt::for_publication_fixture(
        parent,
        SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: "fixture".into(),
            provider_state_version: 1,
            issued_at: at.clone(),
            expires_at: String::new(),
            grant_fingerprint: "a".repeat(64),
        },
        BootstrapRuntimeResponse::new(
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
        WorkspaceId("wks_original".into()),
        profile.clone(),
    );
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
