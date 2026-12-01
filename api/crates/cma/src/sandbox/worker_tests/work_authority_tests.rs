use super::*;
use crate::sandbox::workspace_worker::WorkspaceWorkerConfig;
use layer2_core::sandbox::store::{WorkAuthorityProtocol, WORK_LEASE_SECONDS, WORK_RENEW_SECONDS};

mod workspace;

mod b1_mongo_contracts {
    use super::super::harness::fenced_mongo::{allocation_proof, Fixture, LeaseTiming::*};
    use super::super::lifecycle_failure_clock_tests::assert_delayed_effect_retry_preserves_the_admission_clock;
    use super::super::runtime_attachment_tests::fenced_rollback;
    use crate::sandbox::worker::credential_rotation::CredentialReceiverProof;
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
    };
    use crate::sandbox::worker::SandboxReceiverCustody;
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use layer2_core::agent_ownership::WorkScope;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer2_core::sandbox::Sandbox;
    use layer3_adapter::wire::v4::{
        RotateCredentialReceipt, RotateCredentialRequest, RotateCredentialResponse, RuntimeIdentity,
    };
    use mongodb::bson::{self, doc};

    #[derive(Default)]
    struct ActiveCredentialReceiver {
        stale: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    #[async_trait::async_trait]
    impl SandboxReceiverCustody for ActiveCredentialReceiver {
        async fn confirm_epoch(
            &self,
            _: &WorkScope<'_>,
            _: &OperationContext,
        ) -> Result<Option<u64>, SandboxStoreError> {
            panic!("credential maintenance must not claim a Sandbox lifecycle operation");
        }

        async fn confirm_active_credential_receiver(
            &self,
            scope: &WorkScope<'_>,
            sandbox: &Sandbox,
            owner_epoch: u64,
        ) -> Result<Option<CredentialReceiverProof>, SandboxStoreError> {
            assert_eq!(scope.member_instance_id, "fixture-member");
            assert!(matches!(owner_epoch, 0 | 2));
            let binding = sandbox.runtime.as_ref().unwrap();
            Ok(Some(CredentialReceiverProof {
                runtime: RuntimeIdentity {
                    sandbox_id: sandbox.id.to_string(),
                    generation: binding.provision_generation.unwrap()
                        - u64::from(self.stale.load(std::sync::atomic::Ordering::Relaxed)),
                    boot_id: binding.boot_id.clone().unwrap(),
                    home_identity: "fixture-home".into(),
                },
                owner_epoch: 2,
            }))
        }
    }

    struct CredentialDeliveryAdapter {
        rows: mongodb::Collection<bson::Document>,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl CredentialDeliveryAdapter {
        fn new(rows: mongodb::Collection<bson::Document>) -> Self {
            Self {
                rows,
                calls: 0.into(),
            }
        }
    }

    #[async_trait::async_trait]
    impl layer3_adapter::SandboxAdapter for CredentialDeliveryAdapter {
        fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
            Default::default()
        }

        async fn provision(
            &self,
            _: &layer3_adapter::SandboxSpec,
        ) -> layer3_adapter::Result<layer3_adapter::RuntimeHandle> {
            panic!("credential maintenance must retain the existing runtime");
        }

        async fn resources(
            &self,
            _: &layer3_adapter::RuntimeHandle,
        ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
            panic!("credential maintenance uses confirmed receiver custody");
        }

        async fn teardown(&self, _: &layer3_adapter::RuntimeHandle) -> layer3_adapter::Result<()> {
            panic!("credential maintenance must retain the existing runtime");
        }

        async fn rotate_credential(
            &self,
            handle: &layer3_adapter::RuntimeHandle,
            request: &RotateCredentialRequest,
        ) -> layer3_adapter::Result<RotateCredentialResponse> {
            self.calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let runtime = &request.provenance.as_ref().unwrap().runtime;
            assert_eq!(handle.0, "credential-test-runtime");
            assert_eq!(runtime.generation, 3);
            assert_eq!(runtime.boot_id, "b".repeat(32));
            let row = self
                .rows
                .find_one(doc! { "_id": &runtime.sandbox_id })
                .await
                .unwrap()
                .unwrap();
            let generation = row
                .get_document("record")
                .unwrap()
                .get_document("credential")
                .unwrap()
                .get_document("pending")
                .unwrap()
                .get_i64("generation")
                .unwrap();
            assert_eq!(
                request.request.credential.custody_generation,
                u64::try_from(generation).ok()
            );
            let grant = row.get_document("credential_maintenance").unwrap();
            assert_eq!(grant.get_str("member").unwrap(), "fixture-member");
            assert_eq!(grant.get_i64("owner_epoch").unwrap(), 2);
            let keys = layer2_core::DeterministicKeyTree::new(
                &runtime.sandbox_id,
                format!("credential-maintenance:{generation}"),
                request.authority_fence,
            );
            assert_eq!(
                request.request.rt_op_id,
                keys.supervisor_operation_key("rotate_credential").as_str(),
            );
            Ok(RotateCredentialResponse::new(
                request.authority_fence,
                RotateCredentialReceipt {
                    rt_op_id: request.request.rt_op_id.clone(),
                    installed: true,
                },
            ))
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn active_credential_publication_preserves_runtime_and_retires_old_custody() {
        use crate::agent_manager::shard_router::DispatchRouting;
        use crate::sandbox::credential::CredentialMaterial;
        use crate::sandbox::worker::credential_rotation::{
            CredentialMaintenanceGrant, HISTORICAL_CREDENTIAL_WIRE_FENCE,
        };
        use layer2_core::sandbox::store::SandboxStore as _;
        use layer2_core::sandbox::{
            RuntimeBinding, SandboxCredentialAuthority, SandboxCredentialSource, SandboxStatus,
            SandboxWorkStep,
        };
        use sha2::{Digest, Sha256};
        use std::sync::Arc;
        use std::time::{Duration, SystemTime};

        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ActiveBudget).await;
        fixture
            .rows
            .delete_one(doc! { "_id": fixture.ctx.resource_id() })
            .await
            .unwrap();
        let harness = super::Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let at = layer2_core::rfc3339_at(SystemTime::now());
        let boot_id = "b".repeat(32);
        let database = fixture.client.database(&fixture.rows.namespace().db);
        let custody = database.collection::<bson::Document>("sandbox_credentials");
        let usage = database.collection::<bson::Document>("sandbox_usage");
        let routing = DispatchRouting::fixture();
        let placement = routing.snapshot(tokio::time::Instant::now()).unwrap();
        let work_scope = placement.work_scope().unwrap();
        let store = Arc::new(fixture.store.clone());
        let adapter = Arc::new(CredentialDeliveryAdapter::new(fixture.rows.clone()));
        let worker = super::SandboxWorker::new(
            harness.worker_dependencies(
                store.clone(),
                adapter.clone(),
                harness.credentials.clone(),
            ),
            super::SandboxWorkerConfig::new(
                "fixture-unscoped-holder",
                "test",
                super::runtime_image(),
                harness.policy.clone(),
            ),
        );
        worker
            .install_credential_receiver(store, Arc::new(ActiveCredentialReceiver::default()))
            .unwrap();
        for managed in [false, true] {
            let mut sandbox = harness.create().await;
            sandbox.status = SandboxStatus::Active;
            sandbox.work.schedule(SandboxWorkStep::None, at.clone());
            sandbox.runtime = Some(RuntimeBinding {
                boot_id: Some(boot_id.clone()),
                runtime_id: "credential-test-runtime".into(),
                runtime_version: super::runtime_image(),
                provision_generation: Some(3),
                bound_at: at.clone(),
            });
            sandbox.lifecycle.runtime_generation_high_water = 3;
            if !managed {
                sandbox.credential.source = SandboxCredentialSource::Binding {
                    binding_id: "credential-test-binding".into(),
                    tool_endpoint: None,
                };
            }
            let scope =
                layer2_core::profiles::content_digest(&sandbox.credential.effective_reaches())
                    .unwrap();
            let authority = |generation, provider_key_id| SandboxCredentialAuthority {
                generation,
                provider_key_id,
                provider_state_version: 1,
                issued_at: at.clone(),
                expires_at: if managed {
                    "2031-01-01T00:00:00Z".into()
                } else {
                    String::new()
                },
                grant_fingerprint: scope.clone(),
            };
            let previous = authority(1, format!("provided-{}", "a".repeat(64)));
            let value = "synthetic-credential-delivery";
            let pending = authority(2, format!("provided-{:x}", Sha256::digest(value)));
            sandbox.credential.current = Some(previous.clone());
            sandbox.credential.pending = Some(pending.clone());
            sandbox.credential.key_generation = 2;
            sandbox.credential.delivered = true;
            harness.credentials.restore(CredentialMaterial {
                source: sandbox.credential.source.clone(),
                github_route: None,
                sandbox_id: sandbox.id.clone(),
                owner: sandbox.owner.clone(),
                authority: pending.clone(),
                value: crate::auth::persistence::SecretValue::new(value.into()),
            });
            fixture.store.create_sandbox(sandbox.clone()).await.unwrap();
            let lease = ActiveOpLease::successor(
                None,
                "credential-test-revive".into(),
                MajorOpKind::ReviveSandbox,
                "fixture-owner-a".into(),
                fixture.now_ms,
            )
            .unwrap();
            let id = doc! { "_id": sandbox.id.as_str() };
            if managed {
                sandbox = migrate_legacy_credential_rotation(&fixture, &sandbox).await;
                assert!(sandbox.operation_lease().is_none());
                assert_eq!(sandbox.credential.pending.as_ref(), Some(&pending));
                assert_eq!(
                    worker
                        .run_due_in(SystemTime::now(), &routing)
                        .await
                        .unwrap(),
                    0
                );
                let still_pending = fixture
                    .store
                    .get_sandbox(&sandbox.id)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(still_pending, sandbox);
                // The receiver's positive epoch must already be durable before
                // an independent grant can authorize delivery.
                fixture
                    .rows
                    .update_one(
                        doc! { "_id": sandbox.id.as_str(), "owner_epoch": { "$exists": false } },
                        doc! { "$set": { "owner_epoch": 2_i64 } },
                    )
                    .await
                    .unwrap();
            } else {
                fixture.rows.update_one(
                    id.clone(),
                    doc! { "$set": {
                        "op_lease": bson::serialize_to_document(&lease).unwrap(),
                        "owner_epoch": 2_i64,
                        "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox.id.as_str())),
                    }},
                )
                .await
                .unwrap();
                sandbox.hydrate_operation_lease(Some(lease.clone()));
            }
            let due = fixture
                .store
                .due_credential_deliveries(&work_scope, None, 50)
                .await
                .unwrap();
            assert!(due.iter().any(|(candidate, epoch)| {
                candidate.id == sandbox.id && *epoch == 2 && candidate.runtime == sandbox.runtime
            }));
            let previous_filter = doc! {
                "sandbox_id": sandbox.id.as_str(),
                "owner": sandbox.owner.as_str(),
                "provider_key_id": &previous.provider_key_id,
            };
            custody.insert_one(previous_filter.clone()).await.unwrap();

            let phases = fixture.store.sandbox_phases("active");
            if managed {
                use std::sync::atomic::Ordering;

                let previous_calls = adapter.calls.load(Ordering::Relaxed);
                let now_ms = phases.server_time_ms().await.unwrap();
                let now =
                    SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(now_ms).unwrap());
                let scope_mismatch =
                    layer2_core::profiles::content_digest(&[layer2_core::ServiceId::new(
                        "different-scope",
                    )])
                    .unwrap();
                for (expires_at, scope) in [
                    (now - Duration::from_secs(60), &pending.grant_fingerprint),
                    (
                        now + super::CREDENTIAL_EXPIRY_MARGIN,
                        &pending.grant_fingerprint,
                    ),
                    (now + Duration::from_secs(86_400), &scope_mismatch),
                ] {
                    let mut expired = pending.clone();
                    expired.expires_at = layer2_core::rfc3339_at(expires_at);
                    expired.grant_fingerprint = scope.clone();
                    fixture.rows.update_one(
                        doc! { "_id": sandbox.id.as_str() },
                        doc! { "$set": { "record.credential.pending": bson::serialize_to_document(&expired).unwrap() } },
                    ).await.unwrap();
                    harness.credentials.restore(CredentialMaterial {
                        source: sandbox.credential.source.clone(),
                        github_route: None,
                        sandbox_id: sandbox.id.clone(),
                        owner: sandbox.owner.clone(),
                        authority: expired.clone(),
                        value: crate::auth::persistence::SecretValue::new(value.into()),
                    });
                    assert_eq!(
                        worker
                            .run_due_in(SystemTime::now(), &routing)
                            .await
                            .unwrap(),
                        0
                    );
                    let retained = fixture
                        .store
                        .get_sandbox(&sandbox.id)
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(retained.credential.current.as_ref(), Some(&previous));
                    assert_eq!(retained.credential.pending.as_ref(), Some(&expired));
                    assert_eq!(adapter.calls.load(Ordering::Relaxed), previous_calls);
                    assert_eq!(
                        custody
                            .count_documents(previous_filter.clone())
                            .await
                            .unwrap(),
                        1
                    );
                }
                fixture.rows.update_one(
                    doc! { "_id": sandbox.id.as_str() },
                    doc! { "$set": { "record.credential.pending": bson::serialize_to_document(&pending).unwrap() } },
                ).await.unwrap();
                harness.credentials.restore(CredentialMaterial {
                    source: sandbox.credential.source.clone(),
                    github_route: None,
                    sandbox_id: sandbox.id.clone(),
                    owner: sandbox.owner.clone(),
                    authority: pending.clone(),
                    value: crate::auth::persistence::SecretValue::new(value.into()),
                });
            }
            let grant = CredentialMaintenanceGrant {
                member: work_scope.member_instance_id.to_owned(),
                owner_epoch: 2,
                generation: 3,
                boot_id: boot_id.clone(),
                write_fence: i64::try_from(if managed {
                    HISTORICAL_CREDENTIAL_WIRE_FENCE
                } else {
                    lease.op_fence
                })
                .unwrap(),
                lease_until_ms: phases.server_time_ms().await.unwrap() + 15_000,
            };
            let mut stale = grant.clone();
            stale.owner_epoch = 1;
            assert!(!fixture
                .store
                .claim_credential_maintenance(&sandbox, &stale)
                .await
                .unwrap());
            assert_eq!(
                worker
                    .run_due_in(SystemTime::now(), &routing)
                    .await
                    .unwrap(),
                1
            );
            let delivered = fixture
                .store
                .get_sandbox(&sandbox.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(delivered.status, SandboxStatus::Active);
            assert_eq!(delivered.runtime, sandbox.runtime);
            assert_eq!(delivered.work, sandbox.work);
            assert_eq!(delivered.credential.current.as_ref(), Some(&pending));
            assert!(delivered.credential.pending.is_none());
            let active_usage = usage
                .find_one(doc! { "_id": sandbox.id.as_str() })
                .await
                .unwrap()
                .unwrap();
            let cursor = active_usage.get_document("record").unwrap();
            assert_eq!(
                cursor.get_i64("source_revision").unwrap(),
                i64::try_from(delivered.revision).unwrap(),
            );
            assert_eq!(
                cursor.get_i64("source_seq").unwrap(),
                if managed { 0 } else { 1 }
            );

            if managed {
                assert_eq!(delivered.credential.revoke_debt.len(), 1);
                assert_eq!(
                    custody
                        .count_documents(previous_filter.clone())
                        .await
                        .unwrap(),
                    1
                );
                harness.credentials.fail_revokes(1);
                assert!(matches!(
                    worker.run_due_in(SystemTime::now(), &routing).await,
                    Err(SandboxStoreError::Unavailable(_))
                ));
                let waiting = fixture
                    .store
                    .get_sandbox(&sandbox.id)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(waiting, delivered);
                assert_eq!(
                    custody
                        .count_documents(previous_filter.clone())
                        .await
                        .unwrap(),
                    1
                );
                assert_eq!(
                    worker
                        .run_due_in(SystemTime::now(), &routing)
                        .await
                        .unwrap(),
                    0
                );
                // Advance this fixture's persisted cleanup lease instead of waiting 15 seconds.
                let expired = phases.server_time_ms().await.unwrap() - 1;
                let released = fixture.rows.update_one(
                    doc! { "_id": sandbox.id.as_str(), "credential_maintenance.member": work_scope.member_instance_id },
                    doc! { "$set": { "credential_maintenance.lease_until_ms": expired } },
                ).await.unwrap();
                assert_eq!(released.modified_count, 1);
                assert_eq!(
                    worker
                        .run_due_in(SystemTime::now(), &routing)
                        .await
                        .unwrap(),
                    1
                );
                let revoke = format!("revoke:{}", previous.provider_key_id);
                assert_eq!(harness.actions.snapshot(), [revoke.clone(), revoke]);
            } else {
                assert!(delivered.credential.revoke_debt.is_empty());
            }
            assert_eq!(custody.count_documents(previous_filter).await.unwrap(), 0);
            assert!(!fixture
                .store
                .commit_credential_maintenance(&sandbox, &grant, &pending, at.clone())
                .await
                .unwrap());
            let settled = fixture
                .store
                .get_sandbox(&sandbox.id)
                .await
                .unwrap()
                .unwrap();
            assert!(settled.credential.revoke_debt.is_empty());
            assert_eq!(settled.runtime, sandbox.runtime);
            assert_eq!(settled.operation_lease(), sandbox.operation_lease());
            let settled_usage = usage
                .find_one(doc! { "_id": sandbox.id.as_str() })
                .await
                .unwrap()
                .unwrap();
            let cursor = settled_usage.get_document("record").unwrap();
            assert_eq!(
                cursor.get_i64("source_revision").unwrap(),
                i64::try_from(settled.revision).unwrap()
            );
            assert_eq!(cursor.get_i64("source_seq").unwrap(), 1);
            if managed {
                super::super::base_credential_rotation::assert_rotation_due_uses_age_or_expiry(
                    &fixture,
                    &work_scope,
                    &settled,
                )
                .await;
                super::super::hot_scope_tests::assert_live_scope_revision_discovered(
                    &fixture,
                    &work_scope,
                    &settled,
                )
                .await;
            }
        }
        fixture.drop_database().await;
    }

    async fn migrate_legacy_credential_rotation(fixture: &Fixture, sandbox: &Sandbox) -> Sandbox {
        use cma_service_migrations::{lifecycle_v2, Release};
        use layer2_core::sandbox::store::SandboxStore as _;

        let key = doc! { "_id": sandbox.id.as_str() };
        let updated = fixture
            .rows
            .update_one(
                key.clone(),
                doc! {
                    "$set": {
                        "status": "credential_rotating",
                        "record.status": "credential_rotating",
                        "record.work.step": { "kind": "deliver_rotated_credential" },
                        "work_pending": true,
                    },
                    "$unset": { "runtime_generation": "" },
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.matched_count, 1);
        let db = fixture.client.database(&fixture.rows.namespace().db);
        let runner = lifecycle_v2::runner(&db).await.unwrap();
        let manifest = lifecycle_v2::manifest(&db).await.unwrap();
        runner
            .activate("disposable credential fixture")
            .await
            .unwrap();
        let release = Release {
            source: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            image: "example.invalid/cma-agent-manager@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        };
        let result = lifecycle_v2::apply(&runner, &manifest.checksum(), release)
            .await
            .unwrap();
        assert_eq!(result["outcome"], "completed");
        let row = fixture.rows.find_one(key).await.unwrap().unwrap();
        assert_eq!(row.get_str("status").unwrap(), "active");
        assert!(!row.contains_key("op_lease"));
        assert!(!row.contains_key("owner_epoch"));
        assert!(!row.contains_key("runtime_generation"));
        fixture
            .store
            .get_sandbox(&sandbox.id)
            .await
            .unwrap()
            .unwrap()
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn managed_credential_mint_runs_once_through_routed_maintenance() {
        use crate::agent_manager::shard_router::DispatchRouting;
        use crate::sandbox::credential::tests::{
            sandbox as managed_sandbox, RoutedCredentialProvider,
        };
        use crate::sandbox::{CredentialMaterial, SandboxCredentialCustody};
        use crate::store::MongoSandboxCredentialStore;
        use layer2_core::sandbox::store::SandboxStore as _;
        use layer2_core::sandbox::{
            RuntimeBinding, SandboxCredentialAuthority, SandboxStatus, SandboxWorkStep,
        };
        use std::sync::atomic::Ordering;
        use std::sync::Arc;
        use std::time::{Duration, SystemTime};

        for cause in ["scope", "age", "expiry", "historical"] {
            let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ActiveBudget).await;
            fixture
                .rows
                .delete_one(doc! { "_id": fixture.ctx.resource_id() })
                .await
                .unwrap();
            let database_name = fixture.rows.namespace().db;
            let custody = Arc::new(
                MongoSandboxCredentialStore::open_maintenance_fixture(
                    &fixture.client,
                    &database_name,
                )
                .await,
            );
            let provider = RoutedCredentialProvider::new(custody.clone()).await;
            let harness = super::Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
            let routing = DispatchRouting::fixture();
            let placement = routing.snapshot(tokio::time::Instant::now()).unwrap();
            let scope = placement.work_scope().unwrap();
            let now = SystemTime::now();
            let at = layer2_core::rfc3339_at(now);
            let mut sandbox = managed_sandbox();
            sandbox.status = SandboxStatus::Active;
            sandbox.updated_at = at.clone();
            sandbox.work.schedule(SandboxWorkStep::None, at.clone());
            sandbox.runtime = Some(RuntimeBinding {
                boot_id: Some("b".repeat(32)),
                runtime_id: "credential-test-runtime".into(),
                runtime_version: super::runtime_image(),
                provision_generation: Some(3),
                bound_at: at.clone(),
            });
            sandbox.lifecycle.runtime_generation_high_water = 3;
            let previous = SandboxCredentialAuthority {
                generation: 1,
                provider_key_id: "fixture-previous-key".into(),
                provider_state_version: 1,
                issued_at: layer2_core::rfc3339_at(if cause == "age" {
                    now - Duration::from_secs(43_300)
                } else {
                    now
                }),
                expires_at: layer2_core::rfc3339_at(
                    now + Duration::from_secs(if cause == "expiry" { 60 } else { 86_400 }),
                ),
                grant_fingerprint: layer2_core::profiles::content_digest(
                    &sandbox.credential.effective_reaches(),
                )
                .unwrap(),
            };
            sandbox.credential.current = Some(previous.clone());
            sandbox.credential.key_generation = 1;
            sandbox.credential.delivered = true;
            let displaced = (cause == "historical").then(|| SandboxCredentialAuthority {
                generation: 2,
                provider_key_id: "fixture-historical-pending".into(),
                // Provider-domain grant from the pre-cutover format.
                grant_fingerprint:
                    "34de009b3661f958d0a3f28d82b985ae3603004ff69874c584686153bf568496".into(),
                ..previous.clone()
            });
            if let Some(displaced) = &displaced {
                sandbox.credential.pending = Some(displaced.clone());
                sandbox.credential.key_generation = displaced.generation;
                custody
                    .seed_managed_material_fixture(&CredentialMaterial {
                        sandbox_id: sandbox.id.clone(),
                        owner: sandbox.owner.clone(),
                        source: sandbox.credential.source.clone(),
                        authority: displaced.clone(),
                        github_route: None,
                        value: crate::auth::persistence::SecretValue::new(
                            "fixture-historical-custody".into(),
                        ),
                    })
                    .await;
            }
            fixture.store.create_sandbox(sandbox.clone()).await.unwrap();
            if displaced.is_some() {
                sandbox = migrate_legacy_credential_rotation(&fixture, &sandbox).await;
                assert_eq!(sandbox.credential.pending, displaced);
            }
            fixture
                .rows
                .update_one(
                    doc! { "_id": sandbox.id.as_str() },
                    doc! { "$set": {
                        "owner_epoch": 2_i64,
                        "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox.id.as_str())),
                    } },
                )
                .await
                .unwrap();
            if cause == "scope" {
                super::super::hot_scope_tests::assert_live_scope_revision_discovered(
                    &fixture, &scope, &sandbox,
                )
                .await;
            }
            let before = fixture
                .store
                .get_sandbox(&sandbox.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(before.credential.pending, displaced);
            let generation = before.credential.next_generation().unwrap();
            let store = Arc::new(fixture.store.clone());
            let adapter = Arc::new(CredentialDeliveryAdapter::new(fixture.rows.clone()));
            let receiver = ActiveCredentialReceiver::default();
            let stale = receiver.stale.clone();
            let worker = super::SandboxWorker::new(
                harness.worker_dependencies(
                    store.clone(),
                    adapter.clone(),
                    provider.controller.clone(),
                ),
                super::SandboxWorkerConfig::new(
                    "fixture-holder",
                    "test",
                    super::runtime_image(),
                    harness.policy.clone(),
                ),
            );
            worker
                .install_scoped_operations(
                    store,
                    receiver,
                    fenced_rollback::unused_revive_effects(&fixture),
                )
                .unwrap();
            worker
                .install_managed_credential_maintenance(
                    provider.controller.clone(),
                    custody.clone(),
                )
                .unwrap();

            if displaced.is_some() {
                stale.store(true, Ordering::Relaxed);
                assert_eq!(
                    worker
                        .run_due_in(SystemTime::now(), &routing)
                        .await
                        .unwrap(),
                    0
                );
                assert!(provider.mint_requests().is_empty());
                assert_eq!(adapter.calls.load(Ordering::Relaxed), 0);
                assert_eq!(
                    fixture.store.get_sandbox(&sandbox.id).await.unwrap(),
                    Some(before.clone())
                );
                stale.store(false, Ordering::Relaxed);
            }
            if cause == "scope" {
                qualify_previous_unknown_mint(&fixture, &worker, &routing, &before, &provider)
                    .await;
            }
            assert_eq!(
                worker
                    .run_due_in(SystemTime::now(), &routing)
                    .await
                    .unwrap(),
                1,
                "{cause}"
            );
            let minted = fixture
                .store
                .get_sandbox(&sandbox.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(minted.credential.current.as_ref(), Some(&previous));
            let authority = minted.credential.pending.as_ref().unwrap();
            assert_eq!(authority.generation, generation);
            assert!(generation > before.credential.service_access_generation_floor());
            let requests = provider.mint_requests();
            assert_eq!(requests.len(), 1);
            let mint_key = layer2_core::DeterministicKeyTree::new(
                sandbox.id.as_str(),
                format!("credential-maintenance:{generation}"),
                crate::sandbox::worker::credential_rotation::HISTORICAL_CREDENTIAL_WIRE_FENCE,
            )
            .credential_issuance_key();
            assert_eq!(
                requests[0]["name"],
                format!("cma:test:{}", mint_key.as_str())
            );
            let services = requests[0]["allowed_service_ids"].as_array().unwrap();
            assert!(services.contains(&serde_json::json!("provider-service-id")));
            assert_eq!(
                services.contains(&serde_json::json!("provider-github-id")),
                cause == "scope"
            );
            assert!(provider.revoked().is_empty());
            assert_eq!(adapter.calls.load(Ordering::Relaxed), 0);

            assert_eq!(
                worker
                    .run_due_in(SystemTime::now(), &routing)
                    .await
                    .unwrap(),
                1,
                "{cause}"
            );
            let delivered = fixture
                .store
                .get_sandbox(&sandbox.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(delivered.credential.current.as_ref(), Some(authority));
            assert!(delivered.credential.pending.is_none());
            let expected_revokes = displaced
                .iter()
                .map(|authority| authority.provider_key_id.clone())
                .chain(std::iter::once(previous.provider_key_id.clone()))
                .collect::<Vec<_>>();
            let queued = delivered
                .credential
                .revoke_debt
                .iter()
                .map(|debt| debt.provider_key_id.clone())
                .collect::<Vec<_>>();
            assert_eq!(queued, expected_revokes);
            assert_eq!(adapter.calls.load(Ordering::Relaxed), 1);
            assert!(provider.revoked().is_empty());

            for _ in &expected_revokes {
                assert_eq!(
                    worker
                        .run_due_in(SystemTime::now(), &routing)
                        .await
                        .unwrap(),
                    1,
                    "{cause}"
                );
            }
            let settled = fixture
                .store
                .get_sandbox(&sandbox.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(settled.status, SandboxStatus::Active);
            assert_eq!(settled.runtime, before.runtime);
            assert_eq!(settled.lifecycle, before.lifecycle);
            assert_eq!(settled.work, before.work);
            assert!(settled.credential.revoke_debt.is_empty());
            assert_eq!(
                worker
                    .run_due_in(SystemTime::now(), &routing)
                    .await
                    .unwrap(),
                0,
                "{cause}"
            );
            assert_eq!(provider.revoked(), expected_revokes);
            if let Some(displaced) = &displaced {
                assert!(custody
                    .get(&sandbox.id, displaced.generation)
                    .await
                    .unwrap()
                    .is_none());
            }
            assert_eq!(provider.mint_requests(), requests);
            fixture.drop_database().await;
        }
    }

    async fn qualify_previous_unknown_mint(
        fixture: &Fixture,
        worker: &super::SandboxWorker,
        routing: &crate::agent_manager::shard_router::DispatchRouting,
        sandbox: &layer2_core::sandbox::Sandbox,
        provider: &crate::sandbox::credential::tests::RoutedCredentialProvider,
    ) {
        use crate::sandbox::{CredentialIssuance, IssuanceIdentity, IssuanceState};
        use crate::store::outbox_debts::CredentialTarget;
        use layer2_core::{CompensationDebtKind, DeterministicKeyTree, OutboxStatus};
        use std::time::SystemTime;

        let id = sandbox.id.as_str();
        let previous_op = "previous-revive";
        let fence = 1_u64;
        let mint = DeterministicKeyTree::new(id, previous_op, fence)
            .credential_issuance_key()
            .to_string();
        let provider_identity = "a".repeat(64);
        let request_digest = "b".repeat(64);
        let at = layer2_core::rfc3339_at(SystemTime::now());
        let intent = CredentialIssuance {
            operation_id: mint.clone(),
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            generation: sandbox.credential.key_generation,
            identity: IssuanceIdentity::Prepared {
                provider_identity: provider_identity.clone(),
                request_digest: request_digest.clone(),
            },
            original_holder: "previous-revive-holder".into(),
            original_fence: fence,
            owner_authority: None,
            created_at: at.clone(),
            next_check_at: at,
            state: IssuanceState::Unknown,
        };
        let database = fixture.client.database(&fixture.rows.namespace().db);
        let intents = database.collection::<bson::Document>("sandbox_credential_issuance");
        let debts = database.collection::<bson::Document>("outbox_debts");
        let stored = bson::serialize_to_document(&intent).unwrap();
        intents
            .insert_one(doc! { "_id": id, "document_schema_version": 1_i64, "record": &stored })
            .await
            .unwrap();
        let debt_kind = CompensationDebtKind::CredentialRevoke;
        let debt_key =
            cma_service_migrations::lifecycle_v2::debt_key(id, debt_kind.as_str(), fence);

        for invalid in ["missing", "digest", "owner", "phase"] {
            if invalid != "missing" {
                let target = CredentialTarget::Mint {
                    mint_op_id: mint.clone(),
                    provider_identity: provider_identity.clone(),
                    request_digest: if invalid == "digest" {
                        "c".repeat(64)
                    } else {
                        request_digest.clone()
                    },
                };
                let mut row = doc! {
                    "_id": &debt_key, "debt_key": &debt_key, "kind": debt_kind.as_str(),
                    "sandbox_id": id, "resource_id": id, "resource_kind": "sandbox",
                    "owner_id": sandbox.owner.as_str(), "op_id": previous_op,
                    "op_fence": 1_i64, "shard_id": i32::from(layer2_core::sandbox_shard_id(id)),
                    "status": OutboxStatus::Settled.as_str(), "source_guard": bson::Bson::Null,
                    "created_at_ms": fixture.now_ms, "next_attempt_at_ms": fixture.now_ms,
                    "attempts": 1_i64,
                    "payload": { "targets": [bson::serialize_to_document(&target).unwrap()] },
                    "settlement": { "at_ms": fixture.now_ms, "evidence_id": "previous-mint-cleaned" },
                };
                if invalid == "owner" {
                    row.insert("owner_id", vec![sandbox.owner.as_str()]);
                }
                if invalid == "phase" {
                    row.insert("status", vec![OutboxStatus::Settled.as_str()]);
                }
                debts
                    .replace_one(doc! { "_id": &debt_key }, row)
                    .upsert(true)
                    .await
                    .unwrap();
            }
            assert!(
                worker.run_due_in(SystemTime::now(), routing).await.is_err(),
                "{invalid}"
            );
            assert!(provider.mint_requests().is_empty());
            let row = intents.find_one(doc! { "_id": id }).await.unwrap().unwrap();
            assert_eq!(row.get_document("record").unwrap(), &stored);
            fixture.rows.update_one(
                doc! { "_id": id, "credential_maintenance.member": "fixture-member" },
                doc! { "$set": { "credential_maintenance.lease_until_ms": fixture.now_ms - 1 } },
            ).await.unwrap();
        }
        debts
            .update_one(
                doc! { "_id": debt_key },
                doc! { "$set": { "status": OutboxStatus::Settled.as_str() } },
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn create_mint_reservation_keeps_one_identity_after_takeover() {
        use crate::store::outbox_debts::{
            DebtResource, DebtWriter, DispatchReservation, Origin, PreparedMintIdentity,
        };
        use layer2_core::SubjectId;

        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ActiveBudget).await;
        let mut ctx = fixture.ctx.clone();
        ctx.lease = ActiveOpLease::successor(
            None,
            "fixture-create-mint".into(),
            MajorOpKind::ProvisionSandbox,
            "fixture-owner-a".into(),
            fixture.now_ms,
        )
        .unwrap();
        let owner = SubjectId::new("fixture-owner");
        let filter = doc! { "_id": ctx.resource_id() };
        fixture
            .rows
            .update_one(
                filter.clone(),
                doc! { "$set": {
                    "owner": owner.as_str(),
                    "status": "provisioning",
                    "op_lease": bson::serialize_to_document(&ctx.lease).unwrap(),
                }},
            )
            .await
            .unwrap();
        let origin = Origin {
            resource: DebtResource::Sandbox(ctx.sandbox_id.clone()),
            sandbox_id: ctx.sandbox_id.clone(),
            owner_id: owner.clone(),
            op_id: ctx.lease.op_id.clone(),
            op_fence: ctx.lease.originating_fence(),
            write_fence: ctx.lease.op_fence,
        };
        let mut tx = fixture.client.start_session().await.unwrap();
        tx.start_transaction().await.unwrap();
        let key = ctx.keys().credential_issuance_key();
        let guard = fixture
            .store
            .outbox_debts()
            .put_guard(&mut tx, &origin, &key, fixture.now_ms)
            .await
            .unwrap();
        tx.commit_guarded().await.unwrap();
        let phases = fixture.store.sandbox_phases("provisioning");
        let prepared = PreparedMintIdentity {
            provider_identity: "fixture-issuer".into(),
            request_digest: "a".repeat(64),
        };
        assert_eq!(
            phases
                .reserve_create_mint(&ctx, &owner, &prepared)
                .await
                .unwrap(),
            Confirmed::Applied(DispatchReservation::Reserved),
        );
        assert_eq!(
            phases
                .reserve_create_mint(&ctx, &owner, &prepared)
                .await
                .unwrap(),
            Confirmed::Applied(DispatchReservation::Existing),
        );

        // Expire the first claim while preserving the admitted hard deadline.
        ctx.lease.lease_until_ms = fixture.now_ms;
        fixture
            .rows
            .update_one(
                filter,
                doc! { "$set": { "op_lease.lease_until_ms": fixture.now_ms } },
            )
            .await
            .unwrap();
        let Confirmed::Applied(successor) = phases
            .claim_expired_operation(&ctx, "fixture-owner-b", 2)
            .await
            .unwrap()
        else {
            panic!("expected a successor mint custodian");
        };
        assert_eq!(successor.keys().credential_issuance_key(), key);
        assert_eq!(
            phases
                .reserve_create_mint(&ctx, &owner, &prepared)
                .await
                .unwrap(),
            Confirmed::StaleFence,
        );
        assert_eq!(
            phases
                .reserve_create_mint(&successor, &owner, &prepared)
                .await
                .unwrap(),
            Confirmed::Applied(DispatchReservation::Existing),
        );
        let debts = fixture
            .client
            .database(&fixture.rows.namespace().db)
            .collection::<bson::Document>("outbox_debts");
        let row = debts
            .find_one(doc! { "_id": &guard.debt_key })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            row.get_document("payload")
                .unwrap()
                .get_str("mint_op_id")
                .unwrap(),
            key.as_str()
        );
        assert_eq!(
            debts
                .count_documents(doc! { "sandbox_id": ctx.resource_id() })
                .await
                .unwrap(),
            1
        );
        fixture.drop_database().await;
        assert_create_mint_custody().await;
    }

    async fn assert_create_mint_custody() {
        use crate::sandbox::credential::tests::{
            sandbox as managed_sandbox, RoutedCredentialProvider,
        };
        use crate::store::outbox_debts::{DebtResource, DebtWriter, Origin};
        use crate::store::MongoSandboxCredentialStore;
        use layer2_core::sandbox::store::SandboxStore as _;
        use std::sync::Arc;
        use std::time::SystemTime;

        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ActiveBudget).await;
        let sandbox = managed_sandbox();
        fixture.store.create_sandbox(sandbox.clone()).await.unwrap();
        let custody = Arc::new(
            MongoSandboxCredentialStore::open_maintenance_fixture(
                &fixture.client,
                &fixture.rows.namespace().db,
            )
            .await,
        );
        let provider = RoutedCredentialProvider::new(custody.clone()).await;
        let mut ctx = fixture.ctx.clone();
        ctx.sandbox_id = sandbox.id.clone();
        ctx.lease = ActiveOpLease::successor(
            None,
            "fixture-create-custody".into(),
            MajorOpKind::ProvisionSandbox,
            "fixture-owner-a".into(),
            fixture
                .store
                .sandbox_phases("provisioning")
                .server_time_ms()
                .await
                .unwrap(),
        )
        .unwrap();
        fixture.rows.update_one(doc! { "_id": sandbox.id.as_str() }, doc! { "$set": {
            "owner_epoch": 1_i64, "runtime_generation": 5_i64,
            "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox.id.as_str())),
            "op_quiescence_target": bson::serialize_to_document(&ctx.quiescence_target).unwrap(),
            "op_lease": bson::serialize_to_document(&ctx.lease).unwrap(),
        }}).await.unwrap();
        let origin = Origin {
            resource: DebtResource::Sandbox(sandbox.id.clone()),
            sandbox_id: sandbox.id.clone(),
            owner_id: sandbox.owner.clone(),
            op_id: ctx.lease.op_id.clone(),
            op_fence: ctx.lease.originating_fence(),
            write_fence: ctx.lease.op_fence,
        };
        let mut tx = fixture.client.start_session().await.unwrap();
        tx.start_transaction().await.unwrap();
        let key = ctx.keys().credential_issuance_key();
        fixture
            .store
            .outbox_debts()
            .put_guard(&mut tx, &origin, &key, fixture.now_ms)
            .await
            .unwrap();
        tx.commit_guarded().await.unwrap();

        let issued = provider
            .controller
            .issue_for_create(&custody, &sandbox, &ctx, SystemTime::now())
            .await
            .unwrap();
        let replay = provider
            .controller
            .issue_for_create(&custody, &sandbox, &ctx, SystemTime::now())
            .await
            .unwrap();
        assert_eq!(issued.authority, replay.authority);
        assert_eq!(issued.authority.generation, 1);
        assert_eq!(issued.value.expose(), replay.value.expose());
        tx.start_transaction().await.unwrap();
        for expected in [replay.authority.clone(), {
            let mut mismatched = replay.authority.clone();
            mismatched.provider_state_version += 1;
            mismatched
        }] {
            let result = custody
                .accepted_create_mint_in_session(&mut tx, &sandbox, &ctx, &expected)
                .await;
            assert_eq!(result.is_ok(), expected == replay.authority);
        }
        tx.abort_guarded().await.unwrap();
        let requests = provider.mint_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["name"], format!("cma:test:{}", key.as_str()));
        fixture.drop_database().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn routed_sweep_settles_a_sealed_retirement_without_receiver_custody() {
        use crate::agent_manager::shard_router::DispatchRouting;
        use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
        use layer2_core::sandbox::store::SandboxStore as _;
        use std::sync::Arc;
        use std::time::{Duration, SystemTime};

        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ActiveBudget).await;
        let harness = super::Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let parent = harness.create().await;
        fixture.store.create_sandbox(parent.clone()).await.unwrap();
        let request = RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "routed-retirement-fixture",
            member: "original-retire-member",
            now_ms: fixture.now_ms - 60_000,
        };
        let outcome = fixture.store.seal_retirement(&request).await.unwrap();
        assert!(matches!(outcome, RetirementOutcome::Sealed(_)));
        let filter = doc! { "_id": parent.id.as_str() };
        let sealed = fixture
            .rows
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(sealed.get("owner_epoch").is_none());
        assert!(sealed.get("op_quiescence_target").is_none());

        harness
            .worker
            .install_sealed_retirements(Arc::new(fixture.store.clone()))
            .unwrap();
        let router = DispatchRouting::fixture();
        assert_eq!(
            harness
                .worker
                .run_due_in(SystemTime::now(), &router)
                .await
                .unwrap(),
            1,
        );
        let settled = fixture.rows.find_one(filter).await.unwrap().unwrap();
        assert_eq!(settled.get_str("status").unwrap(), "retired");
        assert_eq!(
            settled.get("retirement_seal"),
            sealed.get("retirement_seal")
        );
        assert_eq!(
            harness
                .worker
                .run_due_in(SystemTime::now(), &router)
                .await
                .unwrap(),
            0,
        );
        fixture.drop_database().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn terminal_receipt_binds_generation_change_and_same_session_companions() {
        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ActiveBudget).await;
        let phases = fixture.store.sandbox_phases("reviving");
        let companion = fixture
            .client
            .database(&fixture.rows.namespace().db)
            .collection::<bson::Document>("terminal_fixture_companions");
        let mutation = |generation| {
            doc! { "$set": { "status": "active", "runtime_generation": generation } }
        };
        let prepare = |generation, payload| {
            phases
                .prepare_phase_c(
                    &fixture.ctx,
                    mutation(generation),
                    doc! { "companion_id": "fixture-companion", "payload": payload },
                )
                .unwrap()
        };
        let intended = prepare(6_i64, "first");
        let mut session = fixture.client.start_session().await.unwrap();
        for commit in [false, true] {
            session.start_transaction().await.unwrap();
            assert_eq!(
                phases
                    .publish_terminal_in_session(&intended, &mut session)
                    .await
                    .unwrap(),
                Confirmed::Applied(()),
            );
            companion
                .insert_one(doc! { "_id": "fixture-companion", "payload": "first" })
                .session(&mut session)
                .await
                .unwrap();
            if commit {
                session.commit_transaction().await.unwrap();
            } else {
                session.abort_guarded().await.unwrap();
                assert_eq!(companion.count_documents(doc! {}).await.unwrap(), 0);
                let row = fixture
                    .rows
                    .find_one(doc! { "_id": fixture.ctx.resource_id() })
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(row.get_str("status").unwrap(), "reviving");
                assert!(row.get("op_terminal_result").is_none());
            }
        }
        session.start_transaction().await.unwrap();
        for (write, outcome) in [
            (prepare(6, "first"), Confirmed::Replayed(())),
            (prepare(6, "changed"), Confirmed::Superseded),
            (prepare(7, "first"), Confirmed::Superseded),
        ] {
            assert_eq!(
                phases
                    .publish_terminal_in_session(&write, &mut session)
                    .await
                    .unwrap(),
                outcome,
            );
        }
        session.abort_guarded().await.unwrap();
        assert_eq!(companion.count_documents(doc! {}).await.unwrap(), 1);
        let row = fixture
            .rows
            .find_one(doc! { "_id": fixture.ctx.resource_id() })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_i64("runtime_generation").unwrap(), 6);
        fixture.drop_database().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn terminal_write_rechecks_server_time_after_transaction_reads() {
        for (rollback, expire_lease) in [(false, false), (false, true), (true, true)] {
            let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ActiveBudget).await;
            let phases = fixture.store.sandbox_phases("reviving");
            let mut ctx = fixture.ctx.clone();
            let now = phases.server_time_ms().await.unwrap();
            let expires = now + 1_000;
            if expire_lease {
                ctx.lease.lease_until_ms = expires;
            } else {
                ctx.lease.deadline_at_ms = expires;
            }
            if rollback {
                ctx.lease.phase = OpExecPhase::FencingRollback;
            }
            fixture
                .rows
                .update_one(
                    doc! { "_id": ctx.resource_id() },
                    doc! { "$set": {
                        "op_lease": bson::serialize_to_document(&ctx.lease).unwrap(),
                        "op_rollback_cause": "effect_refused",
                    }},
                )
                .await
                .unwrap();
            let mut session = fixture.client.start_session().await.unwrap();
            session.start_transaction().await.unwrap();
            assert!(fixture
                .rows
                .find_one(doc! {
                    "_id": ctx.resource_id(),
                    "$expr": { "$gt": [expires, { "$toLong": "$$NOW" }] },
                })
                .session(&mut session)
                .await
                .unwrap()
                .is_some());
            let status = if rollback { "paused" } else { "active" };
            let mutation = doc! { "$set": { "status": status } };
            let write = if rollback {
                phases
                    .prepare_phase_r(
                        &ctx,
                        allocation_proof(&ctx, 0).unwrap(),
                        RollbackCause::EffectRefused,
                        mutation,
                        doc! {},
                    )
                    .unwrap()
            } else {
                phases.prepare_phase_c(&ctx, mutation, doc! {}).unwrap()
            };
            while phases.server_time_ms().await.unwrap() < expires {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            assert_eq!(
                phases
                    .publish_terminal_in_session(&write, &mut session)
                    .await
                    .unwrap(),
                Confirmed::Superseded,
            );
            session.abort_guarded().await.unwrap();
            assert_eq!(fixture.read_lease().await, ctx.lease);
            let row = fixture
                .rows
                .find_one(doc! { "_id": ctx.resource_id() })
                .await
                .unwrap()
                .unwrap();
            assert_eq!(row.get_str("status").unwrap(), "reviving");
            assert!(row.get("op_terminal_result").is_none());
            fixture.drop_database().await;
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn sandbox_takeover_continues_the_budget_and_fences_the_old_holder() {
        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ExpiredLease).await;
        fenced_rollback::assert_withdrawn_placement_cannot_take_over(&fixture).await;
        fixture.drop_database().await;

        for (member, epoch) in [("fixture-owner-a", 1), ("fixture-owner-b", 2)] {
            let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ExpiredLease).await;
            let successor = fixture.take_over(member, epoch).await;
            assert_eq!(successor.lease.owner_member, member);
            assert_eq!(successor.owner_epoch, epoch);
            assert_eq!(successor.lease.op_id, fixture.ctx.lease.op_id);
            assert_eq!(successor.lease.op_fence, fixture.ctx.lease.op_fence + 1);
            assert_eq!(successor.quiescence_key(), fixture.ctx.quiescence_key());
            assert_eq!(
                successor.lease.deadline_at_ms,
                fixture.ctx.lease.deadline_at_ms
            );
            let phases = fixture.store.sandbox_phases("reviving");
            assert_eq!(
                phases
                    .commit_success_phase(&successor, doc! { "$set": { "status": "active" } })
                    .await
                    .unwrap(),
                Confirmed::Superseded
            );
            let mut stale_expiry = successor.clone();
            stale_expiry.lease.lease_until_ms = fixture.ctx.lease.lease_until_ms;
            assert_eq!(
                phases
                    .claim_expired_operation(&stale_expiry, member, epoch)
                    .await
                    .unwrap(),
                Confirmed::Superseded
            );
            assert_eq!(fixture.read_lease().await, successor.lease);
            let cause = RollbackCause::Deadline;
            assert_eq!(
                phases
                    .mark_fencing_rollback(&fixture.ctx, Some(cause))
                    .await
                    .unwrap(),
                Confirmed::StaleFence
            );
            assert_eq!(
                phases
                    .mark_fencing_rollback(&successor, Some(cause))
                    .await
                    .unwrap(),
                Confirmed::Applied(cause)
            );
            fixture.drop_database().await;
        }
        super::super::lifecycle_failure_clock_tests::assert_standalone_retry_after_lease_expiry()
            .await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn diagnostic_renewal_conflict_keeps_execution_origin_and_stale_worker_fenced() {
        assert_delayed_effect_retry_preserves_the_admission_clock().await;
        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ExpiredLease).await;
        let successor = fixture.take_over("fixture-owner-b", 2).await;
        let phases = fixture.store.sandbox_phases("reviving");
        let renewal_ms = successor.lease.lease_until_ms - 4_999;
        assert_eq!(
            phases
                .renew_operation_lease(&fixture.ctx, renewal_ms)
                .await
                .unwrap(),
            Confirmed::StaleFence
        );
        let expected = successor.lease.renew(renewal_ms).unwrap();
        assert_eq!(
            phases
                .renew_operation_lease(&successor, renewal_ms)
                .await
                .unwrap(),
            Confirmed::Applied(expected.clone())
        );
        let stale = phases
            .commit_success_phase(&fixture.ctx, doc! { "$set": { "status": "active" } })
            .await
            .unwrap();
        assert_eq!(stale, Confirmed::StaleFence);
        assert_eq!(fixture.read_lease().await, expected);
        fixture.drop_database().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn late_running_request_cannot_recreate_after_fence() {
        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ElapsedBudget).await;
        super::super::harness::fenced_mongo::assert_late_allocation_refused(&fixture).await;
        fixture.drop_database().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn elapsed_never_commits_before_exact_pod_absence() {
        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ElapsedBudget).await;
        fenced_rollback::assert_elapsed_waits_for_pods(&fixture).await;
        fixture.drop_database().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn restart_between_r1_r2_r3_resumes_without_extending_deadline() {
        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ElapsedBudget).await;
        fenced_rollback::assert_restarts_through_scoped_worker(&fixture).await;
        fixture.drop_database().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
    async fn b1_recovery_resolves_ambiguous_r1_commit_and_refuses_late_c() {
        let fixture = Fixture::open("CHRONO_TEST_MONGODB_FAILPOINT_URI", ActiveBudget).await;
        let admin = fixture.client.database("admin");
        admin.run_command(doc! {
            "configureFailPoint": "failCommand", "mode": { "times": 15_i32 },
            "data": {
                "failCommands": ["commitTransaction"],
                "appName": fixture.rows.namespace().db,
                "writeConcernError": { "code": 64, "errmsg": "fixture lost commit acknowledgement" },
                "errorLabels": ["UnknownTransactionCommitResult"],
            },
        }).await.unwrap();
        let phases = fixture.store.sandbox_phases("reviving");
        let marker = phases
            .mark_fencing_rollback(&fixture.ctx, Some(RollbackCause::EffectRefused))
            .await;
        admin
            .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
            .await
            .unwrap();
        assert_eq!(
            marker.unwrap(),
            Confirmed::Replayed(RollbackCause::EffectRefused)
        );
        let lease = fixture.read_lease().await;
        assert_eq!(lease.op_fence, fixture.ctx.lease.op_fence);
        assert_eq!(lease.phase, OpExecPhase::FencingRollback);
        assert_eq!(
            phases
                .commit_success_phase(&fixture.ctx, doc! { "$set": { "status": "active" } })
                .await
                .unwrap(),
            Confirmed::Superseded
        );
        assert_eq!(fixture.read_lease().await, lease);
        fixture.drop_database().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn superseding_retire_invalidates_old_proof() {
        use cma_am_mongo_primitives::guarded::{preempt_with_fence, PreemptionOutcome};

        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ElapsedBudget).await;
        let phases = fixture.store.sandbox_phases("reviving");
        let cause = RollbackCause::Deadline;
        assert_eq!(
            phases
                .mark_fencing_rollback(&fixture.ctx, Some(cause))
                .await
                .unwrap(),
            Confirmed::Applied(cause)
        );
        let mut rollback = fixture.ctx.clone();
        rollback.lease = fixture.read_lease().await;
        let proof = allocation_proof(&rollback, 0).unwrap();
        let retire = ActiveOpLease::successor(
            Some(&rollback.lease),
            "fixture-retire".into(),
            MajorOpKind::RetireSandbox,
            "fixture-owner-a".into(),
            fixture.now_ms,
        )
        .unwrap();
        let mut tx = fixture.client.start_session().await.unwrap();
        tx.start_transaction().await.unwrap();
        let next = preempt_with_fence(
            &fixture.rows,
            &mut tx,
            rollback.resource_id(),
            bson::serialize_to_document(&retire).unwrap(),
            doc! { "$set": { "status": "retiring" } },
        )
        .await
        .unwrap();
        assert_eq!(
            next,
            PreemptionOutcome::Applied {
                fence: rollback.lease.op_fence + 1
            }
        );
        tx.commit_guarded().await.unwrap();
        assert_eq!(
            phases
                .commit_rollback_phase(
                    &rollback,
                    proof,
                    cause,
                    doc! { "$set": { "status": "paused" } }
                )
                .await
                .unwrap(),
            Confirmed::StaleFence
        );
        assert_eq!(fixture.read_lease().await.op_id, retire.op_id);
        fixture.drop_database().await;
    }
}

#[test]
fn production_builders_separate_authority_duration_from_effect_timeout() {
    let sandbox =
        || SandboxWorkerConfig::new("worker", "test", runtime_image(), SandboxPolicy::default());
    let workspace = || WorkspaceWorkerConfig::new("worker", "test");
    assert_eq!(sandbox().lease_duration, Duration::from_secs(900));
    assert_eq!(workspace().lease_duration, Duration::from_secs(900));
    assert_eq!(
        sandbox()
            .with_execution(Default::default())
            .with_replicas(false)
            .lease_duration,
        Duration::from_secs(1860)
    );
    assert_eq!(
        workspace()
            .with_execution(Default::default())
            .with_replicas(false)
            .lease_duration,
        Duration::from_secs(1860)
    );
    for duration in [
        sandbox()
            .with_execution(Default::default())
            .with_replicas(true)
            .lease_duration,
        sandbox()
            .with_replicas(true)
            .with_execution(Default::default())
            .lease_duration,
        workspace()
            .with_execution(Default::default())
            .with_replicas(true)
            .lease_duration,
        workspace()
            .with_replicas(true)
            .with_execution(Default::default())
            .lease_duration,
    ] {
        assert_eq!(duration, Duration::from_secs(WORK_LEASE_SECONDS));
        assert!(duration <= Duration::from_secs(15));
    }
    const { assert!(WORK_RENEW_SECONDS <= 3) };
}

#[tokio::test(start_paused = true)]
async fn composed_sandbox_worker_renews_while_credential_future_is_pending() {
    let h = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = h.create().await;
    let now = start_time(&created);
    h.run(&created.id, now).await;
    h.run(&created.id, now).await;
    let mut protected = h.stored(&created.id).await;
    let revision = protected.revision;
    protected.work.authority_protocol = Some(WorkAuthorityProtocol::RenewedV1);
    protected.revision += 1;
    h.store.save_sandbox(revision, protected).await.unwrap();
    let blocked = BlockingCredentials::new(h.credentials.clone());
    let worker = renewable(&h, blocked.clone());
    let entered = blocked.entered.notified();
    let id = created.id.clone();
    let running = tokio::spawn(async move { worker.run_one(&id, now).await });
    entered.await;
    let initial = h.stored(&created.id).await.work.lease.unwrap();
    for _ in 0..7 {
        tokio::time::advance(Duration::from_secs(3)).await;
        tokio::task::yield_now().await;
    }
    let extended = h.stored(&created.id).await.work.lease.unwrap();
    assert_eq!(extended.holder, initial.holder);
    assert_eq!(extended.fence, initial.fence);
    assert!(extended.expires_at > rfc3339_at(now + Duration::from_secs(21)));
    assert!(h
        .store
        .claim_sandbox_work(
            &created.id,
            "survivor",
            rfc3339_at(now + Duration::from_secs(21)),
            rfc3339_at(now + Duration::from_secs(36))
        )
        .await
        .unwrap()
        .is_none());
    blocked.release.notify_one();
    assert_eq!(running.await.unwrap(), Ok(true));
    let finished = h.stored(&created.id).await;
    assert_eq!(
        finished.work.step,
        SandboxWorkStep::DeliverInitialCredential
    );
    assert!(finished.work.lease.is_none());
    assert_eq!(h.actions.snapshot(), ["mint:1"]);
}

#[tokio::test(start_paused = true)]
async fn two_instance_owner_abort_is_taken_over_after_fifteen_seconds_once() {
    let h = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let (created, now) = prepare_renewable_sandbox(&h).await;

    let owner_credentials = BlockingCredentials::new(h.credentials.clone());
    let owner = renewable_for(&h, "owner-a", owner_credentials.clone());
    let successor = renewable_for(&h, "owner-b", h.credentials.clone());
    let id = created.id.clone();
    let owner_task = tokio::spawn({
        let owner = owner.clone();
        async move { owner.run_one(&id, now).await }
    });
    owner_credentials.entered.notified().await;

    // The owner is terminated while its credential effect is still pending.
    // Aborting the task models process loss and drops its local authority.
    let fault_at = tokio::time::Instant::now();
    owner_task.abort();
    assert!(owner_task.await.unwrap_err().is_cancelled());
    tokio::time::advance(Duration::from_secs(WORK_LEASE_SECONDS)).await;
    tokio::task::yield_now().await;
    let takeover = successor.run_one(&created.id, now + Duration::from_secs(WORK_LEASE_SECONDS));
    assert!(takeover.await.unwrap());
    let takeover_at = tokio::time::Instant::now();

    let takeover_time = takeover_at - fault_at;
    assert!(takeover_time <= Duration::from_secs(WORK_LEASE_SECONDS));
    let finished = h.stored(&created.id).await;
    assert!(finished.work.lease.is_none());
    assert_eq!(h.actions.snapshot(), ["mint:1"]);
}

async fn prepare_renewable_sandbox(h: &Harness) -> (Sandbox, SystemTime) {
    let created = h.create().await;
    let now = start_time(&created);
    h.run(&created.id, now).await;
    h.run(&created.id, now).await;
    let mut protected = h.stored(&created.id).await;
    let revision = protected.revision;
    protected.work.authority_protocol = Some(WorkAuthorityProtocol::RenewedV1);
    protected.revision += 1;
    h.store.save_sandbox(revision, protected).await.unwrap();
    (created, now)
}

fn renewable(h: &Harness, credentials: Arc<dyn SandboxCredentialController>) -> Arc<SandboxWorker> {
    renewable_for(h, "renewed-worker", credentials)
}

fn renewable_for(
    h: &Harness,
    holder: &str,
    credentials: Arc<dyn SandboxCredentialController>,
) -> Arc<SandboxWorker> {
    SandboxWorker::new(
        SandboxWorkerDependencies {
            store: h.store.clone(),
            adapter: h.adapter.clone(),
            credentials,
            workspaces: Arc::new(WorkspaceRecorder {
                actions: h.actions.clone(),
            }),
            agents: Arc::new(AgentStopRecorder {
                actions: h.actions.clone(),
            }),
            registry: h.registry.clone(),
            updates: DurableAgentUpdateRecorder::new(h.store.clone()),
            operations: AgentOperationService::new(h.store.clone(), h.registry.clone()),
        },
        SandboxWorkerConfig::new(holder, "test", runtime_image(), h.policy.clone())
            .with_execution(Default::default())
            .with_replicas(true),
    )
}

#[tokio::test]
async fn diagnostic_claim_refusal_keeps_the_original_error_without_effects() {
    use crate::sandbox::lifecycle_failure::{CauseClass, Origin};
    let h = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = h.create().await;
    let worker = renewable_for(&h, "", h.credentials.clone());
    let failure = worker
        .run_one_diagnostic(&created.id, start_time(&created))
        .await
        .unwrap_err();
    assert_eq!(failure.observation.origin, Origin::Claim);
    assert_eq!(
        failure.observation.cause_class,
        CauseClass::StoredDataInvalid
    );
    assert!(matches!(
        failure.into_compatibility(),
        SandboxStoreError::Corrupt(_)
    ));
    assert_eq!(h.stored(&created.id).await, created);
    assert!(h.actions.snapshot().is_empty());
}

#[tokio::test(start_paused = true)]
async fn diagnostic_renewal_conflict_keeps_execution_origin_and_stale_worker_fenced() {
    use crate::sandbox::lifecycle_failure::{CauseClass, Origin};
    let h = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let (created, now) = prepare_renewable_sandbox(&h).await;
    let blocked = BlockingCredentials::new(h.credentials.clone());
    let worker = renewable(&h, blocked.clone());
    let id = created.id.clone();
    let running = tokio::spawn(async move { worker.run_one_diagnostic(&id, now).await });
    blocked.entered.notified().await;
    let mut current = h.stored(&created.id).await;
    let revision = current.revision;
    current.work.lease.as_mut().unwrap().holder = "successor".into();
    current.revision += 1;
    h.store
        .save_sandbox(revision, current.clone())
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(WORK_RENEW_SECONDS)).await;
    let failure = running.await.unwrap().unwrap_err();
    assert_eq!(failure.observation.origin, Origin::Execute);
    assert_eq!(failure.observation.cause_class, CauseClass::StoreConflict);
    assert_eq!(failure.into_compatibility(), SandboxStoreError::Conflict);
    assert_eq!(h.stored(&created.id).await, current);
    assert!(h.actions.snapshot().is_empty());
}
