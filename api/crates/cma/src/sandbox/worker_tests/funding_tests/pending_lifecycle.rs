use super::*;
use crate::sandbox::worker_tests::native_suspension_tests::{runtime_image, FencedNativeFixture};
use layer2_core::sandbox::financial_admission::SpendingAction;
use layer2_core::sandbox::financial_admission::{
    hold::{HoldIntent, HoldResult, HoldStanding},
    RestrictionReason,
};
use layer2_core::sandbox::{AgentReadService, AgentStatus};
use layer2_core::{Authorization, Caller, Capability, SubjectId};

#[derive(Default)]
pub(in crate::sandbox::worker_tests) struct Standing {
    pub(in crate::sandbox::worker_tests) restricted: AtomicBool,
    unavailable: AtomicBool,
    pub(in crate::sandbox::worker_tests) refused: std::sync::Mutex<Vec<SpendingAction>>,
}

#[async_trait::async_trait]
impl SandboxFundingAdapter for Standing {
    fn checks_current_spending(&self) -> bool {
        true
    }

    async fn require_spending(
        &self,
        _: &Sandbox,
        action: SpendingAction,
    ) -> Result<(), FundingError> {
        if self.unavailable.load(Ordering::SeqCst) {
            self.refused.lock().unwrap().push(action);
            return Err(FundingError::Retryable("fixture standing outage".into()));
        }
        if self.restricted.load(Ordering::SeqCst) {
            self.refused.lock().unwrap().push(action);
            return Err(FundingError::Unfunded("fixture restriction".into()));
        }
        Ok(())
    }

    async fn ensure_coverage(
        &self,
        _: &Sandbox,
        _: SystemTime,
    ) -> Result<Option<u64>, FundingError> {
        Ok(None)
    }

    async fn settle(&self, _: &Sandbox, _: SystemTime) -> Result<(), FundingError> {
        Ok(())
    }

    async fn renew_due(&self, _: SystemTime) -> Result<usize, FundingError> {
        Ok(0)
    }
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn pending_create_rechecks_standing_before_provider_allocation() {
    let standing = Arc::new(Standing::default());
    let fixture = FencedNativeFixture::new()
        .await
        .with_funding(standing.clone());
    let created = fixture.create_without_bootstrap_agents().await;
    let calls = fixture.backend().calls.snapshot().len();
    standing.restricted.store(true, Ordering::SeqCst);
    fixture
        .drive(&created.id, SandboxStatus::Failed, &runtime_image())
        .await;

    assert_eq!(
        *standing.refused.lock().unwrap(),
        [SpendingAction::CreateSandbox]
    );
    let failed = fixture.stored(&created.id).await;
    assert!(failed.runtime.is_none());
    assert!(!fixture.backend().calls.snapshot()[calls..]
        .iter()
        .any(|call| call == "create"));
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn cold_home_takeover_recovers_recorded_dispatch_during_restriction() {
    use crate::store::HomeDispatch;
    use layer2_core::sandbox::SandboxHome;
    use layer3_adapter::{HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeScope};

    let standing = Arc::new(Standing::default());
    let mut fixture = FencedNativeFixture::new()
        .await
        .with_funding(standing.clone());
    let created = fixture.create_without_bootstrap_agents().await;
    let shard = layer2_core::sandbox_shard_id(created.id.as_str());
    let ctx = fixture
        .store
        .read_admitted_sandbox_operation(&created.id, shard)
        .await
        .unwrap()
        .unwrap();
    let mut parent = fixture
        .store
        .read_executing_create(&ctx)
        .await
        .unwrap()
        .unwrap();
    let mut home =
        SandboxHome::reserve(&parent.id, super::super::home_tests::home_policy()).unwrap();
    home.request.scope =
        Some(HomeVolumeScope::from_authority("fixture-storage", &["c6-recovery"]).unwrap());
    let request = home.request.clone();
    parent.lifecycle.home = Some(Box::new(home));
    let original_revision = parent.revision;
    parent.revision += 1;
    fixture
        .store
        .begin_cold_create_allocation(&ctx)
        .await
        .unwrap();
    fixture
        .store
        .save_cold_create_progress(&ctx, original_revision, &parent)
        .await
        .unwrap();
    assert!(!fixture
        .store
        .recorded_cold_home_dispatch(&ctx, &request)
        .await
        .unwrap());
    assert!(!fixture
        .worker(&runtime_image())
        .require_unrecorded_home_spending(&fixture.store, &ctx, &parent, &request)
        .await
        .unwrap());
    let (left, right) = tokio::join!(
        fixture.store.dispatch_cold_home(&ctx, &request),
        fixture.store.dispatch_cold_home(&ctx, &request),
    );
    assert!(matches!(
        (left.unwrap(), right.unwrap()),
        (Some(HomeDispatch::First), Some(HomeDispatch::Observe))
            | (Some(HomeDispatch::Observe), Some(HomeDispatch::First))
    ));

    standing.restricted.store(true, Ordering::SeqCst);
    let db = fixture.database();
    let reopened = crate::store::MongoSandboxStore::open(db.client(), db.name())
        .await
        .unwrap();
    reopened
        .install_sandbox_admission_routing_fixture()
        .unwrap();
    let resumed = reopened
        .read_admitted_sandbox_operation(&created.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resumed.lease.op_id, ctx.lease.op_id);
    assert!(reopened
        .recorded_cold_home_dispatch(&resumed, &request)
        .await
        .unwrap());
    assert!(fixture
        .worker(&runtime_image())
        .require_unrecorded_home_spending(&reopened, &resumed, &parent, &request)
        .await
        .unwrap());
    assert!(standing.refused.lock().unwrap().is_empty());
    let mut unrelated = request.clone();
    unrelated.volume_id = "fixture-unrelated-home".into();
    assert!(fixture
        .worker(&runtime_image())
        .require_unrecorded_home_spending(&reopened, &resumed, &parent, &unrelated)
        .await
        .is_err());
    standing.unavailable.store(true, Ordering::SeqCst);
    let receipt = HomeVolumeReceipt {
        volume_id: request.volume_id.clone(),
        request_sha256: request.computed_sha256(),
        storage_reference: "fixture-c6-recovered-home".into(),
        storage_generation: "fixture-generation".into(),
        native_authority: None,
    };
    let attachment = HomeVolumeAttachment {
        request,
        receipt: receipt.clone(),
    };
    let adapter = Arc::new(
        CodexAdapter::with_backend(
            fixture.runtime_observations().clone(),
            CodexSandboxSpec::default(),
        )
        .with_home_volumes(Arc::new(super::mongo::FundingHome(attachment))),
    );
    fixture.store = Arc::new(reopened);
    let worker = fixture.worker_with_default_home_policy(&runtime_image(), adapter.clone());
    assert!(worker
        .run_one(&created.id, SystemTime::now())
        .await
        .unwrap());
    let recovered = fixture.stored(&created.id).await;
    assert_eq!(recovered.lifecycle.home.unwrap().receipt, Some(receipt));
    assert!(recovered.runtime.is_none());
    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
    assert_eq!(
        *standing.refused.lock().unwrap(),
        [SpendingAction::CreateSandbox]
    );
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn pending_revive_rechecks_standing_before_provider_resume() {
    let standing = Arc::new(Standing::default());
    let fixture = FencedNativeFixture::new()
        .await
        .with_funding(standing.clone());
    let image = runtime_image();
    let created = fixture.create_without_bootstrap_agents().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let paused = fixture.pause(&active).await;
    fixture
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            paused.id.clone(),
            paused.owner.clone(),
            layer2_core::now_rfc3339(),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    assert_eq!(
        fixture.stored(&paused.id).await.status,
        SandboxStatus::Reviving
    );
    let calls = fixture.backend().calls.snapshot().len();

    standing.restricted.store(true, Ordering::SeqCst);
    let refused = fixture
        .drive(&paused.id, SandboxStatus::Paused, &image)
        .await;
    assert_eq!(
        *standing.refused.lock().unwrap(),
        [SpendingAction::ResumeSandbox]
    );
    assert!(refused.runtime.is_none());
    assert_eq!(refused.lifecycle.home, paused.lifecycle.home);
    assert!(!fixture.backend().calls.snapshot()[calls..]
        .iter()
        .any(|call| call == "resume"));
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn financial_pause_keeps_owner_history_readable_until_manual_resume() {
    let mut fixture = FencedNativeFixture::new().await;
    let image = runtime_image();
    let created = fixture.create_with_empty_bootstrap_roster().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let agent = fixture.prepare_agent(&active, SystemTime::now(), 1).await;
    let active = fixture.stored(&active.id).await;
    let now = u64::try_from(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let observe = |sandbox: &Sandbox, revision, restriction| {
        HoldIntent::for_observation(
            sandbox,
            &HoldStanding {
                owner: &sandbox.owner,
                account_ref: "fixture-paused-history",
                standing_revision: revision,
                policy_version: "fixture-v1",
                valid_until_ms: now + 30_000,
                restriction,
            },
        )
        .unwrap()
    };
    let held = fixture
        .store
        .apply_financial_hold(
            observe(&active, 1, Some(RestrictionReason::BufferExceeded)),
            now,
        )
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        fixture.store.reconcile_financial_lifecycle(&held).await,
        HoldResult::Accepted { .. }
    ));
    let paused = fixture
        .drive(&active.id, SandboxStatus::Paused, &image)
        .await;
    assert!(paused.has_financial_hold());
    assert_eq!(paused.lifecycle.home, active.lifecycle.home);
    assert!(paused.runtime.is_none());

    let caller = |subject| Caller::new(subject, Authorization::new([Capability::UseOwnSandboxes]));
    let reads = AgentReadService::new(
        fixture.store.clone(),
        Arc::new(crate::projections::UnavailableSandboxResources),
    );
    let (stored, history) = reads
        .log_snapshot(&caller(agent.owner.clone()), &agent.id)
        .await
        .unwrap();
    assert_eq!(stored.status, AgentStatus::Paused);
    assert!(!history.is_empty());
    assert!(reads
        .log_snapshot(&caller(SubjectId::new("fixture-foreign")), &agent.id)
        .await
        .is_err());
    assert_eq!(fixture.stored(&active.id).await, paused);

    let cleared = fixture
        .store
        .apply_financial_hold(observe(&paused, 2, None), now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        fixture.store.reconcile_financial_lifecycle(&cleared).await,
        HoldResult::AlreadyApplied
    );
    assert_eq!(
        fixture.stored(&active.id).await.status,
        SandboxStatus::Paused
    );
    fixture
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            active.id.clone(),
            active.owner.clone(),
            layer2_core::now_rfc3339(),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    let resumed = fixture
        .drive(&active.id, SandboxStatus::Active, &image)
        .await;
    assert_eq!(resumed.lifecycle.home, active.lifecycle.home);
    fixture.finish().await;
}
