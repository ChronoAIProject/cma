use super::*;
use crate::sandbox::funding::{FundingError, SandboxFundingAdapter};

struct Funding {
    adapter: Arc<dyn SandboxAdapter>,
    denied: AtomicBool,
    admissions: AtomicUsize,
    settlements: AtomicUsize,
}
#[async_trait::async_trait]
impl SandboxFundingAdapter for Funding {
    async fn ensure_coverage(
        &self,
        _: &Sandbox,
        _: SystemTime,
    ) -> Result<Option<u64>, FundingError> {
        self.admissions.fetch_add(1, Ordering::SeqCst);
        if self.denied.load(Ordering::SeqCst) {
            Err(FundingError::Unfunded("insufficient credits".into()))
        } else {
            Ok(None)
        }
    }
    async fn settle(&self, _: &Sandbox, _: SystemTime) -> Result<(), FundingError> {
        assert!(
            self.adapter.runtime_inventory().await.unwrap().is_empty(),
            "provider teardown must precede settlement intent"
        );
        self.settlements.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn renew_due(&self, _: SystemTime) -> Result<usize, FundingError> {
        Ok(0)
    }
}
pub(super) mod mongo {
    use super::*;
    use layer2_core::sandbox::lifecycle::OpExecPhase;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn unfunded_provisioning_never_creates_runtime_and_publishes_failure() {
        exercise_create_funding(true).await;
        exercise_create_funding(false).await;
    }

    async fn exercise_create_funding(denied: bool) {
        use crate::sandbox::credential::tests::RoutedCredentialProvider;
        use crate::sandbox::worker::fenced_timeout::{
            Confirmed, FencedTimeoutGuard, Outcome, RollbackCause, TimeoutPersistence,
        };
        use crate::sandbox::worker_tests::native_suspension_tests::runtime_image;
        use crate::store::{DefaultProfileSpec, MongoProfileStore, MongoSandboxStore};
        use layer2_core::profiles::ThinkingEffort;
        use layer2_core::sandbox::store::{
            SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore,
        };
        use layer2_core::sandbox::SandboxHome;
        use layer3_adapter::{HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeScope};
        use mongodb::bson::{doc, Document};

        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let name = format!("cma_s1_funding_{}", uuid::Uuid::new_v4().simple());
        let profiles = MongoProfileStore::open(&client, &name).await.unwrap();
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
                &layer2_core::profiles::PublicValueTestScanner([]),
            )
            .await
            .unwrap();
        let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
        store.install_sandbox_admission_routing_fixture().unwrap();

        let h = Harness::new(vec![], 0, Duration::ZERO).await;
        let mut sandbox = h.create().await;
        sandbox.name = "funding-fixture".into();
        let id = sandbox.id.clone();
        let at = layer2_core::now_rfc3339();
        store
            .admit_sandbox(
                SandboxAdmission::new(
                    sandbox,
                    SandboxAdmissionName::Allocate("funding-fixture".into()),
                    1,
                    at.clone(),
                )
                .unwrap(),
            )
            .await
            .unwrap();
        let claim = store
            .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
            .await
            .unwrap()
            .unwrap();
        let mut sandbox = store.read_executing_create(&claim).await.unwrap().unwrap();
        let mut home = SandboxHome::reserve(&id, super::home_tests::home_policy()).unwrap();
        home.request.scope =
            Some(HomeVolumeScope::from_authority("fixture-storage", &["funding-fixture"]).unwrap());
        home.bind(HomeVolumeReceipt {
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "fixture-home".into(),
            storage_generation: "fixture-generation".into(),
            native_authority: None,
        })
        .unwrap();
        let attachment: HomeVolumeAttachment = home.attachment().unwrap();
        sandbox.lifecycle.home = Some(Box::new(home));
        let revision = sandbox.revision;
        sandbox.revision += 1;
        store
            .core()
            .begin_cold_create_allocation(&claim)
            .await
            .unwrap();
        store
            .core()
            .save_cold_create_progress(
                &claim,
                revision,
                &sandbox,
                crate::store::sandbox_replacement_fields,
            )
            .await
            .unwrap();

        let mut spec = CodexSandboxSpec::default();
        spec.deployment.image.uri = runtime_image();
        let adapter: Arc<dyn SandboxAdapter> = Arc::new(
            CodexAdapter::with_backend(h.backend.clone(), spec)
                .with_home_volumes(Arc::new(FundingHome(attachment))),
        );
        let funding = Arc::new(Funding {
            adapter: adapter.clone(),
            denied: AtomicBool::new(denied),
            admissions: AtomicUsize::new(0),
            settlements: AtomicUsize::new(0),
        });
        let custody = Arc::new(store.create_credential_custody_fixture().await);
        let credentials = RoutedCredentialProvider::new(custody.clone()).await;
        let worker = SandboxWorker::new_with_funding(
            h.worker_dependencies(
                store.clone(),
                adapter.clone(),
                credentials.controller.clone(),
            ),
            SandboxWorkerConfig::new(
                &claim.lease.owner_member,
                "test",
                runtime_image(),
                h.policy.clone(),
            ),
            funding.clone(),
        );
        let phases = store.sandbox_phases("provisioning");
        let now_ms = phases.server_time_ms().await.unwrap();
        let clock = || now_ms;
        let outcome = FencedTimeoutGuard::new(&phases, &clock)
            .run(
                &claim,
                worker.execute_cold_create_in_fixture_scope(
                    &store,
                    Some(&credentials.controller),
                    &custody,
                    &claim,
                ),
                async |rollback| {
                    assert!(denied, "funded control reached rollback");
                    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
                    let persisted = store
                        .read_admitted_sandbox_operation(
                            &id,
                            layer2_core::sandbox_shard_id(id.as_str()),
                        )
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(&persisted, rollback);
                    assert_eq!(persisted.lease.op_kind, MajorOpKind::ProvisionSandbox);
                    assert_eq!(persisted.lease.op_id, claim.lease.op_id);
                    assert_eq!(
                        persisted.lease.originating_fence(),
                        claim.lease.originating_fence()
                    );
                    assert_eq!(persisted.lease.phase, OpExecPhase::FencingRollback);
                    assert_eq!(
                        phases.mark_fencing_rollback(rollback, None).await.unwrap(),
                        Confirmed::Replayed(RollbackCause::EffectRefused),
                    );
                    let proof =
                        super::harness::fenced_mongo::allocation_proof(rollback, 0).unwrap();
                    Ok(worker
                        .capture_create_rollback(&store, rollback, proof)
                        .await?
                        .map(|(proof, receipt)| (proof, (rollback.clone(), receipt))))
                },
                async |receipt| {
                    assert!(!denied, "denied funding published success");
                    store
                        .commit_cold_create(&claim, &custody, receipt, &at)
                        .await
                },
                async |(proof, (rollback, receipt)), cause| {
                    assert_eq!(cause, RollbackCause::EffectRefused);
                    store
                        .commit_create_rollback(&rollback, proof, cause, receipt, &at)
                        .await
                },
            )
            .await
            .unwrap();
        assert_eq!(funding.admissions.load(Ordering::SeqCst), 1);
        let stored = store.get_sandbox(&id).await.unwrap().unwrap();
        let events = store.sandbox_events(&id, 0, 20).await.unwrap();
        let database = client.database(&name);
        let debts =
            database.collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS);
        let origin = doc! {
            "sandbox_id": id.as_str(),
            "op_id": &claim.lease.op_id,
            "op_fence": i64::try_from(claim.lease.originating_fence()).unwrap(),
        };
        let count = |kind: &str, status: &str| {
            let mut filter = origin.clone();
            filter.extend(doc! {"kind": kind, "status": status});
            debts.count_documents(filter)
        };
        if denied {
            assert_eq!(outcome, Outcome::RolledBack);
            assert_eq!(stored.status, SandboxStatus::Failed);
            assert!(stored.runtime.is_none());
            assert!(adapter.runtime_inventory().await.unwrap().is_empty());
            assert!(
                events.iter().any(|event| matches!(&event.kind,
                SandboxEventKind::Failed { failure } if failure.class == "sandbox_create_refused"))
            );
            assert!(credentials.mint_requests().is_empty());
            assert_eq!(count("credential_revoke", "settled").await.unwrap(), 1);
            assert_eq!(
                debts
                    .count_documents(doc! {
                        "sandbox_id": id.as_str(),
                        "guard_resolution.kind": "dispatch_never_reserved",
                        "mint_dispatched_at_ms": {"$exists": false},
                    })
                    .await
                    .unwrap(),
                1
            );
            assert_eq!(count("home_storage_release", "pending").await.unwrap(), 1);
            assert_eq!(debts.count_documents(origin).await.unwrap(), 2);
        } else {
            assert_eq!(outcome, Outcome::Published);
            assert_eq!(credentials.mint_requests().len(), 1);
            assert_eq!(stored.status, SandboxStatus::Active);
            assert!(stored.runtime.is_some());
            assert!(stored.failure.is_none());
            assert_eq!(adapter.runtime_inventory().await.unwrap().len(), 1);
            assert!(!events
                .iter()
                .any(|event| matches!(event.kind, SandboxEventKind::Failed { .. })));
            assert_eq!(count("credential_revoke", "settled").await.unwrap(), 1);
            assert_eq!(debts.count_documents(origin).await.unwrap(), 1);
        }
        database.drop().await.unwrap();
    }

    pub(in crate::sandbox::worker_tests) struct FundingHome(
        pub(in crate::sandbox::worker_tests) layer3_adapter::HomeVolumeAttachment,
    );

    #[async_trait::async_trait]
    impl layer3_adapter::HomeVolumeStore for FundingHome {
        fn allocation_scope(&self) -> Option<layer3_adapter::HomeVolumeScope> {
            self.0.request.scope.clone()
        }

        async fn inventory(
            &self,
        ) -> layer3_adapter::Result<Vec<layer3_adapter::HomeVolumeAttachment>> {
            Ok(vec![self.0.clone()])
        }

        async fn prepare(
            &self,
            _: &layer3_adapter::HomeVolumeRequest,
        ) -> layer3_adapter::Result<layer3_adapter::HomeVolumeReceipt> {
            panic!("the funding fixture already owns a Home");
        }

        async fn verify(
            &self,
            attachment: &layer3_adapter::HomeVolumeAttachment,
        ) -> layer3_adapter::Result<()> {
            assert_eq!(attachment, &self.0);
            Ok(())
        }

        async fn remove(
            &self,
            _: &layer3_adapter::HomeVolumeRequest,
            _: Option<&layer3_adapter::HomeVolumeReceipt>,
        ) -> layer3_adapter::Result<()> {
            panic!("the funding fixture settles without deleting Home");
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn unfunded_retirement_still_tears_down_without_funding_admission() {
    retirement_funding::exercise(false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_funding_replays_frozen_evidence_after_local_ack_write_failure() {
    retirement_funding::exercise(true).await;
}

mod retirement_funding;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn non_cohort_user_creates_pauses_and_resumes_with_enabled_funding_adapter() {
    use super::native_suspension_tests::{runtime_image, FencedNativeFixture};

    let funding = crate::sandbox::funding::excluded_funding();
    let fixture = FencedNativeFixture::new()
        .await
        .with_funding(funding.clone());
    let created = fixture.create_without_bootstrap_agents().await;
    let id = &created.id;
    let image = runtime_image();
    assert_eq!(
        created.operation_lease().unwrap().op_kind,
        MajorOpKind::ProvisionSandbox
    );
    let active = fixture.drive(id, SandboxStatus::Active, &image).await;
    assert_eq!(active.status, SandboxStatus::Active);
    assert!(active.failure.is_none());
    assert!(active.runtime.is_some());
    let home = active.lifecycle.home.as_deref().unwrap();
    assert!(home.attachment().is_some());
    fixture
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            id.clone(),
            active.owner.clone(),
            layer2_core::now_rfc3339(),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(
        fixture.stored(id).await.operation_lease().unwrap().op_kind,
        MajorOpKind::PauseSandbox
    );
    let paused = fixture.drive(id, SandboxStatus::Paused, &image).await;
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(paused.lifecycle.home.as_deref(), Some(home));
    fixture
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            id.clone(),
            active.owner.clone(),
            layer2_core::now_rfc3339(),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    assert_eq!(
        fixture.stored(id).await.operation_lease().unwrap().op_kind,
        MajorOpKind::ReviveSandbox
    );
    let resumed = fixture.drive(id, SandboxStatus::Active, &image).await;
    assert_eq!(resumed.status, SandboxStatus::Active);
    assert!(resumed.failure.is_none());
    assert!(resumed.runtime.is_some());
    assert_eq!(resumed.lifecycle.home.as_deref(), Some(home));
    assert_eq!(funding.renew_due(SystemTime::now()).await.unwrap(), 0);
    let events = fixture.store.sandbox_events(id, 0, 100).await.unwrap();
    assert!(!events
        .iter()
        .any(|event| matches!(event.kind, SandboxEventKind::Failed { .. })));
    fixture.finish().await;
}
