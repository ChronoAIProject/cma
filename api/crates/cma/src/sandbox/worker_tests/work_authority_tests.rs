use super::*;
use crate::sandbox::workspace_worker::WorkspaceWorkerConfig;
use layer2_core::sandbox::store::{WORK_LEASE_SECONDS, WORK_RENEW_SECONDS};

mod workspace;

mod b1_mongo_contracts {
    mod known_abort;

    use super::super::harness::fenced_mongo::{allocation_proof, Fixture, LeaseTiming::*};
    use super::super::lifecycle_failure_clock_tests::assert_delayed_effect_retry_preserves_the_admission_clock;
    use super::super::runtime_attachment_tests::cold_dispatch;
    use super::super::runtime_attachment_tests::fenced_rollback;
    use crate::agent_manager::takeover::SandboxOperationAuthority;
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
        async fn confirm_operation(
            &self,
            _: &WorkScope<'_>,
            _: &OperationContext,
        ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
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

        async fn reconnect_agent(
            &self,
            _: &layer3_adapter::RuntimeHandle,
            _: u64,
            _: &layer3_adapter::AgentOpenRequest,
            _: &str,
            _: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
        ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
            panic!("credential maintenance must not reconnect an agent");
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
            SandboxWorkState,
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
        super::super::provided_credential_tests::assert_aged_provided_custody_stays_active(
            &fixture,
            &worker,
            &routing,
            &work_scope,
            &harness,
        )
        .await;
        assert_eq!(adapter.calls.load(std::sync::atomic::Ordering::Relaxed), 0);
        for managed in [false, true] {
            let mut sandbox = harness.create().await;
            sandbox.status = SandboxStatus::Active;
            sandbox.work = SandboxWorkState::settled(at.clone());
            sandbox.runtime = Some(RuntimeBinding {
                boot_id: Some(boot_id.clone()),
                runtime_id: "credential-test-runtime".into(),
                runtime_version: super::runtime_image(),
                provision_generation: Some(3),
                bound_at: at.clone(),
            });
            sandbox.lifecycle.runtime_generation_high_water = 3;
            super::super::provided_credential_tests::bind_credential_fixture_home(&mut sandbox);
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
            } else {
                super::super::provided_credential_tests::assert_unmanaged_custody_stays_active(
                    &fixture,
                    &worker,
                    &routing,
                    &work_scope,
                    &settled,
                    &pending,
                )
                .await;
                assert!(!harness
                    .actions
                    .snapshot()
                    .iter()
                    .any(|action| action.starts_with("mint:")));
            }
        }
        fixture.drop_database().await;
    }

    async fn migrate_legacy_credential_rotation(fixture: &Fixture, sandbox: &Sandbox) -> Sandbox {
        use cma_service_migrations::{atomic_lifecycle, Release};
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
        let operator = migration_fixture_user(
            &db,
            "credential-fixture-operator",
            cma_service_migrations::operator_role(db.name(), atomic_lifecycle::LEDGER),
        )
        .await;
        atomic_lifecycle::runner(&operator)
            .await
            .unwrap()
            .activate("disposable credential fixture")
            .await
            .unwrap();
        let migrator = migration_fixture_user(
            &db,
            "credential-fixture-migrator",
            atomic_lifecycle::role(db.name(), true),
        )
        .await;
        let runner = atomic_lifecycle::runner(&migrator).await.unwrap();
        let manifest = runner.manifest(atomic_lifecycle::MIGRATION_ID).unwrap();
        let release = Release {
            source: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            image: "example.invalid/cma-agent-manager@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        };
        let result = atomic_lifecycle::apply(&runner, &manifest.checksum(), release)
            .await
            .unwrap();
        assert_eq!(result["outcome"], "completed");
        for user in ["credential-fixture-operator", "credential-fixture-migrator"] {
            db.run_command(doc! {"dropUser": user}).await.unwrap();
        }
        for role in [
            format!("{}_operator", atomic_lifecycle::LEDGER),
            atomic_lifecycle::role(db.name(), true)
                .get_str("createRole")
                .unwrap()
                .to_owned(),
        ] {
            db.run_command(doc! {"dropRole": role}).await.unwrap();
        }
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

    async fn migration_fixture_user(
        db: &mongodb::Database,
        user: &str,
        role: bson::Document,
    ) -> mongodb::Database {
        use mongodb::options::{ClientOptions, Credential};

        let role_name = role.get_str("createRole").unwrap().to_owned();
        db.run_command(role).await.unwrap();
        let password = uuid::Uuid::new_v4().simple().to_string();
        db.run_command(doc! {"createUser": user, "pwd": &password, "roles": [role_name]})
            .await
            .unwrap();
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.credential = Some(
            Credential::builder()
                .username(user.to_owned())
                .password(password)
                .source(db.name().to_owned())
                .build(),
        );
        mongodb::Client::with_options(options)
            .unwrap()
            .database(db.name())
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
            RuntimeBinding, SandboxCredentialAuthority, SandboxStatus, SandboxWorkState,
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
            sandbox.work = SandboxWorkState::settled(at.clone());
            sandbox.runtime = Some(RuntimeBinding {
                boot_id: Some("b".repeat(32)),
                runtime_id: "credential-test-runtime".into(),
                runtime_version: super::runtime_image(),
                provision_generation: Some(3),
                bound_at: at.clone(),
            });
            sandbox.lifecycle.runtime_generation_high_water = 3;
            super::super::provided_credential_tests::bind_credential_fixture_home(&mut sandbox);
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
            cma_service_migrations::atomic_lifecycle::debt_key(id, debt_kind.as_str(), fence);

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
        super::super::base_lease::assert_stale_mint_worker_is_fenced_after_lease_takeover().await;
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
        let admitted_scope =
            layer2_core::profiles::content_digest(&sandbox.credential.effective_reaches()).unwrap();
        assert_eq!(issued.authority.grant_fingerprint, admitted_scope);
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

        let credentials = fixture
            .client
            .database(&fixture.rows.namespace().db)
            .collection::<mongodb::bson::Document>("sandbox_credentials");
        let filter = doc! {"sandbox_id": sandbox.id.as_str(), "generation": 1_i64};
        let retained = credentials
            .find_one_and_update(
                filter.clone(),
                doc! {"$set": {"grant_fingerprint": "f".repeat(64)}},
            )
            .return_document(mongodb::options::ReturnDocument::After)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            provider
                .controller
                .issue_for_create(&custody, &sandbox, &ctx, SystemTime::now())
                .await,
            Err(crate::sandbox::credential::CredentialError::Uncertain),
        ));
        assert_eq!(provider.mint_requests(), requests);
        assert_eq!(credentials.find_one(filter).await.unwrap(), Some(retained));
        fixture.drop_database().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn operator_retirement_preserves_failed_create_slot_release_in_fresh_readback() {
        use crate::sandbox::credential::tests::sandbox;
        use crate::store::MongoSandboxStore;
        use layer2_core::sandbox::store::{
            SandboxEventStore, SandboxStore, SandboxTransactionStore,
        };
        use layer2_core::sandbox::{SandboxEventKind, SandboxStatus, TypedFailure};

        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ActiveBudget).await;
        let store = fixture
            .store
            .clone()
            .enable_agent_ownership("retire-member".into())
            .await
            .unwrap();
        let fresh = MongoSandboxStore::open(&fixture.client, &fixture.rows.namespace().db)
            .await
            .unwrap();
        let requested_at = "2026-09-05T00:01:00Z";
        for (numbered, taken_over) in [(true, false), (false, false), (true, true)] {
            let mut parent = sandbox();
            parent.id.0 = format!("sbx_operator_retire_{numbered}_{taken_over}");
            parent.name = format!("operator-retire-{numbered}-{taken_over}");
            store.create_sandbox(parent.clone()).await.unwrap();
            let previous_revision = parent.revision;
            parent
                .transition(
                    SandboxStatus::Failed,
                    requested_at.into(),
                    Some(TypedFailure {
                        class: "fixture_failure".into(),
                        detail: "synthetic create failure".into(),
                    }),
                )
                .unwrap();
            parent.work.next_fence = 4;
            store
                .save_sandbox(previous_revision, parent.clone())
                .await
                .unwrap();
            let predecessor = ActiveOpLease::successor(
                None,
                "failed-create".into(),
                MajorOpKind::ProvisionSandbox,
                "creator".into(),
                fixture.now_ms - 60_000,
            )
            .unwrap();
            let predecessor = if taken_over {
                predecessor
                    .take_over("replacement".into(), fixture.now_ms - 50_000)
                    .unwrap()
            } else {
                predecessor
            };
            let encoded = bson::serialize_to_document(&predecessor).unwrap();
            let key = doc! { "_id": parent.id.as_str() };
            let mut fields = doc! { "owner_slot_released": true };
            if numbered {
                fields.insert("op_lease", encoded.clone());
            }
            fixture
                .rows
                .update_one(key.clone(), doc! { "$set": fields })
                .await
                .unwrap();

            let expected = fresh.get_sandbox(&parent.id).await.unwrap().unwrap();
            let admitted = store
                .admit_operator_retirement(&expected, requested_at)
                .await
                .unwrap();
            let row = fixture.rows.find_one(key).await.unwrap().unwrap();
            let marker = row.get_document("operator_retirement_admission").unwrap();
            let observed = marker.get_document("predecessor").unwrap();
            assert_eq!(observed.get_str("status").unwrap(), "failed");
            assert_eq!(
                observed.get("op_lease"),
                Some(&if numbered {
                    bson::Bson::Document(encoded)
                } else {
                    bson::Bson::Null
                })
            );
            let origin = if numbered {
                doc! { "op_id": "failed-create", "op_fence": 1_i64 }
            } else {
                doc! { "op_id": bson::Bson::Null, "op_fence": 3_i64 }
            };
            assert_eq!(
                row.get_document("owner_slot_release_origin").unwrap(),
                &origin
            );
            assert_eq!(
                fresh.get_sandbox(&parent.id).await.unwrap().as_ref(),
                Some(&admitted)
            );
            let events = fresh.sandbox_events(&parent.id, 0, 10).await.unwrap();
            let event = events.last().unwrap();
            assert_eq!(event.appended_at, requested_at);
            assert_eq!(
                event.kind,
                SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Failed,
                    to: SandboxStatus::Retiring,
                }
            );
        }
        fixture.drop_database().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn operator_retirement_accepts_unreserved_managed_create_and_refuses_dispatch() {
        use crate::sandbox::credential::tests::sandbox;
        use crate::store::outbox_debts::{DebtResource, DebtWriter, Origin, PreparedMintIdentity};
        use crate::store::{DefaultProfileSpec, MongoProfileStore, MongoSandboxStore};
        use layer2_core::profiles::{ProfileCapacityBounds, ThinkingEffort};
        use layer2_core::sandbox::store::{
            SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore, SandboxEventStore,
            SandboxStore, SandboxTransactionStore,
        };
        use layer2_core::sandbox::SandboxStatus;
        use layer2_core::CompensationDebtKind::CredentialRevoke;

        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ActiveBudget).await;
        let name = fixture.rows.namespace().db;
        MongoProfileStore::open(&fixture.client, &name)
            .await
            .unwrap()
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
                &[],
            )
            .await
            .unwrap();
        let store = fixture
            .store
            .clone()
            .enable_agent_ownership("retire-member".into())
            .await
            .unwrap();
        store.install_sandbox_admission_routing_fixture().unwrap();
        let fresh = MongoSandboxStore::open(&fixture.client, &name)
            .await
            .unwrap();
        let debts = fixture
            .client
            .database(&name)
            .collection::<bson::Document>("outbox_debts");

        for case in [
            "unreserved",
            "prepared",
            "missing-guard",
            "allocation-dispatch",
        ] {
            let mut parent = sandbox();
            parent.id.0 = format!("sbx_operator_retire_{case}");
            parent.name = format!("operator-retire-{case}");
            parent.profile.digest =
                layer2_core::profiles::content_digest(&parent.profile.content).unwrap();
            assert!(parent.credential.source.is_managed());
            let at = layer2_core::now_rfc3339();
            let input = SandboxAdmission::new(
                parent.clone(),
                SandboxAdmissionName::Allocate(parent.name.clone()),
                16,
                at.clone(),
            )
            .unwrap();
            store.admit_sandbox(input).await.unwrap();
            let expected = fresh.get_sandbox(&parent.id).await.unwrap().unwrap();
            let create = expected.in_flight_operation().unwrap();
            assert_eq!(create.op_kind, MajorOpKind::ProvisionSandbox);
            let origin = Origin {
                resource: DebtResource::Sandbox(parent.id.clone()),
                sandbox_id: parent.id.clone(),
                owner_id: parent.owner.clone(),
                op_id: create.op_id.clone(),
                op_fence: create.originating_fence(),
                write_fence: create.op_fence,
            };
            let guard = crate::store::outbox_debts::GuardRef {
                debt_key: origin.debt_key(CredentialRevoke),
                mint_key: origin.key_tree().credential_issuance_key(),
                origin,
            };
            let debt_key = doc! { "_id": &guard.debt_key };
            let original = debts.find_one(debt_key.clone()).await.unwrap().unwrap();
            assert_eq!(original.get_str("status").unwrap(), "guard_pending");
            assert!(!original.contains_key("prepared"));
            let key = doc! { "_id": parent.id.as_str() };
            if matches!(case, "prepared" | "missing-guard") {
                let mut tx = fixture.client.start_session().await.unwrap();
                tx.start_transaction().await.unwrap();
                store
                    .outbox_debts()
                    .record_mint_dispatch_intent(
                        &mut tx,
                        &guard,
                        &PreparedMintIdentity {
                            provider_identity: "fixture-provider".into(),
                            request_digest: "a".repeat(64),
                        },
                    )
                    .await
                    .unwrap();
                tx.commit_guarded().await.unwrap();
                let reserved = debts.find_one(debt_key.clone()).await.unwrap().unwrap();
                assert!(reserved.contains_key("prepared"));
                if case == "missing-guard" {
                    assert_eq!(
                        debts
                            .delete_one(debt_key.clone())
                            .await
                            .unwrap()
                            .deleted_count,
                        1
                    );
                }
            }
            if case == "allocation-dispatch" {
                fixture.rows.update_one(key.clone(), doc! { "$set": {
                    "op_create_allocation_dispatch": { "op_id": &create.op_id, "origin_fence": 1_i64 },
                } }).await.unwrap();
            }
            let before = fixture.rows.find_one(key.clone()).await.unwrap().unwrap();
            let before_events = fresh.sandbox_events(&parent.id, 0, 10).await.unwrap();
            assert_eq!(before_events.len(), 1);
            let admission = store.admit_operator_retirement(&expected, &at).await;
            let events = fresh.sandbox_events(&parent.id, 0, 10).await.unwrap();
            if case == "unreserved" {
                let retired = admission.unwrap();
                assert_eq!(retired.status, SandboxStatus::Retiring);
                assert_eq!(
                    retired.in_flight_operation().unwrap().op_fence,
                    create.op_fence + 1
                );
                assert_eq!(fresh.get_sandbox(&parent.id).await.unwrap(), Some(retired));
                assert_eq!(events.len(), before_events.len() + 1);
                assert_eq!(debts.find_one(debt_key).await.unwrap(), Some(original));
            } else {
                assert!(
                    matches!(admission, Err(SandboxStoreError::Conflict)),
                    "{case}: {admission:?}"
                );
                assert_eq!(fixture.rows.find_one(key).await.unwrap().unwrap(), before);
                assert_eq!(events, before_events);
            }
        }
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
        let now_ms = fixture
            .store
            .sandbox_phases("retiring")
            .server_time_ms()
            .await
            .unwrap();
        let request = RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "routed-retirement-fixture",
            member: "original-retire-member",
            now_ms,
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
        super::super::lifecycle_failure_clock_tests::assert_sealed_retirement_retries().await;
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
        fenced_rollback::assert_takeover_precedes_receiver_confirmation(&fixture).await;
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
        super::super::lifecycle_failure_clock_tests::assert_live_revival_renews_during_the_effect()
            .await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn expired_cold_create_uses_exact_local_rollback_authority() {
        cold_dispatch::assert_expired_cold_create_uses_exact_local_rollback_authority().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn successor_reconciles_cold_allocation_on_either_side_of_provider_application() {
        cold_dispatch::assert_cold_allocation_reconciled().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn zero_epoch_predecessor_cannot_advance_sandbox_custody() {
        cold_dispatch::assert_zero_epoch_predecessor_cannot_advance_sandbox_custody().await;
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
        crate::sandbox::worker::base_failures::assert_typed_create_failures().await;
        crate::sandbox::worker::exercise_scoped_sandbox_discovery_after_lost_wake().await;
        fixture.drop_database().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
    async fn b1_recovery_resolves_ambiguous_r1_commit_and_refuses_late_c() {
        use crate::store::MongoSandboxStore;
        use mongodb::event::{command::CommandEvent, EventHandler};
        use std::sync::{Arc, Mutex};

        const URI: &str = "CHRONO_TEST_MONGODB_FAILPOINT_URI";
        let fixture = Fixture::open(URI, ActiveBudget).await;
        let database = &fixture.rows.namespace().db;
        let commands = Arc::new(Mutex::new(Vec::new()));
        let observed = Arc::clone(&commands);
        let monitor = EventHandler::callback(move |event| {
            let CommandEvent::Started(event) = event else {
                return;
            };
            let begins = event.command.get_bool("startTransaction").ok() == Some(true);
            if begins || event.command_name == "commitTransaction" {
                let identity = (
                    event.command["lsid"].clone(),
                    event.command["txnNumber"].clone(),
                );
                observed.lock().unwrap().push((begins, identity));
            }
        });
        let mut options = mongodb::options::ClientOptions::parse(std::env::var(URI).unwrap())
            .await
            .unwrap();
        options.app_name = Some(database.clone());
        options.command_event_handler = Some(monitor);
        let client = mongodb::Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&client, database).await.unwrap();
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
        commands.lock().unwrap().clear();
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let metrics = recorder.handle();
        let _recorder = metrics::set_default_local_recorder(&recorder);
        let phases = store.sandbox_phases("reviving");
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
        let commands = std::mem::take(&mut *commands.lock().unwrap());
        let (attempts, commits): (Vec<_>, Vec<_>) =
            commands.into_iter().partition(|(begins, _)| *begins);
        assert_eq!(attempts.len(), 1);
        assert!(commits.len() > 1);
        assert!(commits
            .iter()
            .all(|(_, identity)| *identity == attempts[0].1));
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
        let rendered = metrics.render();
        assert!(
            rendered.lines().any(|line| line
                .starts_with("cma_lifecycle_transaction_seconds_count{")
                && line.contains("operation=\"revive_sandbox\"")
                && line.contains("phase=\"r\"")
                && line.contains("outcome=\"reconciled\"")
                && line.ends_with("} 1")),
            "{rendered}"
        );
        assert!(
            rendered.lines().any(|line| line
                .starts_with("cma_lifecycle_transaction_external_io_total{")
                && line.contains("operation=\"revive_sandbox\"")
                && line.contains("phase=\"r\"")
                && line.ends_with("} 0")),
            "{rendered}"
        );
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
