use super::*;
use crate::sandbox::funding::{FundingError, SandboxFundingAdapter};

struct Funding {
    adapter: Arc<dyn SandboxAdapter>,
    denied: AtomicBool,
    admissions: AtomicUsize,
    settlements: AtomicUsize,
    lose_settlement: AtomicBool,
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
        if self.lose_settlement.swap(false, Ordering::SeqCst) {
            Err(FundingError::Retryable("funding store unavailable".into()))
        } else {
            Ok(())
        }
    }
    async fn renew_due(&self, _: SystemTime) -> Result<usize, FundingError> {
        Ok(0)
    }
}
fn funded_worker(h: &Harness) -> (Arc<SandboxWorker>, Arc<Funding>) {
    let funding = Arc::new(Funding {
        adapter: h.adapter.clone(),
        denied: AtomicBool::new(true),
        admissions: AtomicUsize::new(0),
        settlements: AtomicUsize::new(0),
        lose_settlement: AtomicBool::new(false),
    });
    (worker_with_funding(h, funding.clone()), funding)
}
pub(super) fn worker_with_funding(
    h: &Harness,
    funding: Arc<dyn SandboxFundingAdapter>,
) -> Arc<SandboxWorker> {
    let dependencies = SandboxWorkerDependencies {
        store: h.store.clone(),
        adapter: h.adapter.clone(),
        credentials: h.credentials.clone(),
        workspaces: Arc::new(WorkspaceRecorder {
            actions: h.actions.clone(),
        }),
        registry: h.registry.clone(),
        updates: DurableAgentUpdateRecorder::new(h.store.clone()),
        operations: AgentOperationService::new(h.store.clone(), h.registry.clone()),
    };
    let mut config =
        SandboxWorkerConfig::new("funding-test", "test", runtime_image(), h.policy.clone());
    config.retry_delay = Duration::from_secs(5);
    SandboxWorker::new_with_funding(dependencies, config, funding)
}

mod mongo {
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
                &[],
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
        store.begin_cold_create_allocation(&claim).await.unwrap();
        store
            .save_cold_create_progress(&claim, revision, &sandbox)
            .await
            .unwrap();

        let adapter: Arc<dyn SandboxAdapter> = Arc::new(
            CodexAdapter::with_backend(h.backend.clone(), CodexSandboxSpec::default())
                .with_home_volumes(Arc::new(FundingHome(attachment))),
        );
        let funding = Arc::new(Funding {
            adapter: adapter.clone(),
            denied: AtomicBool::new(denied),
            admissions: AtomicUsize::new(0),
            settlements: AtomicUsize::new(0),
            lose_settlement: AtomicBool::new(false),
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
            assert_eq!(count("credential_revoke", "pending").await.unwrap(), 1);
            assert_eq!(count("home_storage_release", "pending").await.unwrap(), 1);
            assert_eq!(debts.count_documents(origin).await.unwrap(), 2);
        } else {
            assert_eq!(outcome, Outcome::Published);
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

    struct FundingHome(layer3_adapter::HomeVolumeAttachment);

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
async fn unfunded_retirement_still_tears_down_and_retries_settlement_store_failure() {
    let h = Harness::new(vec![], 0, Duration::from_secs(3600)).await;
    let created = h.create().await;
    let now = start_time(&created);
    let active = h.drive_active(&created.id, now).await;
    let mut retiring = active.clone();
    let at = now + Duration::from_secs(10);
    let lease = ActiveOpLease::successor(
        active.operation_lease(),
        "funding-fixture-retire".into(),
        MajorOpKind::RetireSandbox,
        "funding-test".into(),
        i64::try_from(
            at.duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap(),
    )
    .unwrap();
    retiring.begin_retirement(rfc3339_at(at), lease).unwrap();
    h.store
        .save_sandbox(active.revision, retiring)
        .await
        .unwrap();
    let (worker, funding) = funded_worker(&h);
    funding.lose_settlement.store(true, Ordering::SeqCst);
    for step in 1..20 {
        worker
            .run_one(&created.id, now + Duration::from_secs(step * 10))
            .await
            .unwrap();
        if h.stored(&created.id).await.status == SandboxStatus::Retired {
            break;
        }
    }
    assert_eq!(h.stored(&created.id).await.status, SandboxStatus::Retired);
    assert_eq!(funding.admissions.load(Ordering::SeqCst), 0);
    assert_eq!(funding.settlements.load(Ordering::SeqCst), 2);
    assert!(h.adapter.runtime_inventory().await.unwrap().is_empty());
}

#[tokio::test]
async fn non_cohort_user_creates_pauses_and_resumes_with_enabled_funding_adapter() {
    let h = Harness::new(vec![], 0, Duration::from_secs(3600)).await;
    let created = h.create().await;
    let now = start_time(&created);
    let funding = crate::sandbox::funding::excluded_funding();
    let worker = worker_with_funding(&h, funding.clone());
    for _ in 0..20 {
        worker.run_one(&created.id, now).await.unwrap();
        if h.stored(&created.id).await.status == SandboxStatus::Active {
            break;
        }
    }
    let active = h.stored(&created.id).await;
    assert_eq!(active.status, SandboxStatus::Active);
    assert!(active.failure.is_none());
    assert!(active.runtime.is_some());
    let home = active.lifecycle.home.clone();
    let pause_at = now + Duration::from_secs(10);
    h.store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            active.id.clone(),
            active.owner.clone(),
            rfc3339_at(pause_at),
            None,
        ))
        .await
        .unwrap();
    for _ in 0..20 {
        worker.run_one(&active.id, pause_at).await.unwrap();
        if h.stored(&active.id).await.status == SandboxStatus::Paused {
            break;
        }
    }
    assert_eq!(h.stored(&active.id).await.status, SandboxStatus::Paused);
    let revive_at = pause_at + Duration::from_secs(10);
    h.store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            active.id.clone(),
            active.owner.clone(),
            rfc3339_at(revive_at),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    let restarted = worker_with_funding(&h, funding.clone());
    for _ in 0..20 {
        restarted.run_one(&active.id, revive_at).await.unwrap();
        if h.stored(&active.id).await.status == SandboxStatus::Active {
            break;
        }
    }
    let resumed = h.stored(&active.id).await;
    assert_eq!(resumed.status, SandboxStatus::Active);
    assert!(resumed.failure.is_none());
    assert!(resumed.runtime.is_some());
    assert_eq!(resumed.lifecycle.home, home);
    assert_eq!(funding.renew_due(revive_at).await.unwrap(), 0);
    let events = h.store.sandbox_events(&active.id, 0, 100).await.unwrap();
    assert!(!events
        .iter()
        .any(|event| matches!(event.kind, SandboxEventKind::Failed { .. })));
}
