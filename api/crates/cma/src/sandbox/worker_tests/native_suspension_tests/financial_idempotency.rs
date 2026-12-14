use super::*;
use crate::sandbox::funding::lifecycle::LifecycleControl;
use layer2_core::sandbox::financial_admission::{
    hold::{FundingControl, HoldIntent, HoldResult, HoldStanding},
    RestrictionReason,
};
use layer2_core::sandbox::store::SandboxLifecycleCommandResult;
use layer2_core::sandbox_usage::SandboxUsage;
use mongodb::bson::{self, doc, Document};

fn observation(
    sandbox: &Sandbox,
    revision: u64,
    restriction: Option<RestrictionReason>,
) -> HoldIntent {
    HoldIntent::for_observation(
        sandbox,
        &HoldStanding {
            owner: &sandbox.owner,
            account_ref: "fixture-idempotent-finance",
            standing_revision: revision,
            policy_version: "fixture-v1",
            valid_until_ms: 4_102_444_800_000,
            restriction,
        },
    )
    .unwrap()
}

async fn metered(fixture: &FencedNativeFixture, sandbox: &Sandbox) -> (SandboxUsage, u64) {
    let database = fixture.database();
    let row = database
        .collection::<Document>("sandbox_usage")
        .find_one(doc! {"_id": sandbox.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let usage =
        bson::deserialize_from_document(row.get_document("record").unwrap().clone()).unwrap();
    let event_count = database
        .collection::<Document>("sandbox_usage_events")
        .count_documents(doc! {"sandbox_id": sandbox.id.as_str()})
        .await
        .unwrap();
    (usage, event_count)
}

async fn transition_count(
    fixture: &FencedNativeFixture,
    sandbox: &Sandbox,
    from: SandboxStatus,
    to: SandboxStatus,
) -> usize {
    fixture
        .store
        .sandbox_events(&sandbox.id, 0, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|event| {
            matches!(
                event.kind,
                SandboxEventKind::StatusChanged { from: previous, to: next }
                    if previous == from && next == to
            )
        })
        .count()
}

pub(in crate::sandbox) async fn suspend_and_lose_reply(
    fixture: &FencedNativeFixture,
    id: &SandboxId,
    image: &str,
) {
    fixture.backend().lose_suspend.store(true, Ordering::SeqCst);
    assert!(fixture
        .worker(image)
        .run_one(id, SystemTime::now())
        .await
        .unwrap());
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn financial_pause_retry_settles_one_hold_and_one_compute_stop() {
    let fixture = FencedNativeFixture::new().await;
    let image = runtime_image();
    let created = fixture.create_without_bootstrap_agents().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let control = LifecycleControl(fixture.store.clone());
    let intent = observation(&active, 1, Some(RestrictionReason::BufferExceeded));
    let key = intent.delivery_key().unwrap().to_string();
    let active_usage = metered(&fixture, &active).await.0;
    assert!(active_usage.allocation.cpu_millis > 0);
    assert_eq!(
        control.reconcile_financial_hold(intent.clone()).await,
        HoldResult::Accepted {
            operation_id: key.clone()
        }
    );
    let pause = fixture.context(&active.id).await;
    assert_eq!(pause.lease.op_id, key);
    suspend_and_lose_reply(&fixture, &active.id, &image).await;
    assert_eq!(
        fixture.stored(&active.id).await.status,
        SandboxStatus::Pausing
    );
    assert_eq!(
        control.reconcile_financial_hold(intent.clone()).await,
        HoldResult::AlreadyApplied
    );
    let retry = retry_context(&fixture, &pause).await;
    assert_eq!(retry.lease.op_id, key);

    let paused = fixture
        .drive(&active.id, SandboxStatus::Paused, &image)
        .await;
    assert_eq!(
        paused.lifecycle.financial_hold.as_ref().unwrap().intent(),
        &intent
    );
    assert_eq!(paused.lifecycle.home, active.lifecycle.home);
    assert_eq!(physical_count(&fixture, "suspend"), 1);
    assert_eq!(
        transition_count(
            &fixture,
            &paused,
            SandboxStatus::Pausing,
            SandboxStatus::Paused
        )
        .await,
        1
    );
    let settled = metered(&fixture, &paused).await;
    assert_eq!(settled.0.allocation.cpu_millis, 0);
    assert_eq!(
        settled.0.allocation.disk_gib,
        active_usage.allocation.disk_gib
    );
    assert_eq!(
        control.reconcile_financial_hold(intent).await,
        HoldResult::AlreadyApplied
    );
    assert_eq!(fixture.stored(&active.id).await, paused);
    assert_eq!(metered(&fixture, &paused).await, settled);
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn financial_clear_and_resume_retry_once_against_a_competing_pause_replay() {
    let fixture = FencedNativeFixture::new().await.with_funding(Arc::new(
        crate::sandbox::worker_tests::funding_tests::Standing::default(),
    ));
    let image = runtime_image();
    let created = fixture.create_without_bootstrap_agents().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let control = LifecycleControl(fixture.store.clone());
    let restriction = observation(&active, 1, Some(RestrictionReason::BufferExceeded));
    assert!(matches!(
        control.reconcile_financial_hold(restriction.clone()).await,
        HoldResult::Accepted { .. }
    ));
    let paused = fixture
        .drive(&created.id, SandboxStatus::Paused, &image)
        .await;
    let clear = observation(&paused, 2, None);
    assert_eq!(
        control.reconcile_financial_hold(clear.clone()).await,
        HoldResult::AlreadyApplied
    );
    let eligible = fixture.stored(&created.id).await;
    assert_eq!(eligible.revision, paused.revision + 1);
    assert!(!eligible.has_financial_hold());
    let released = metered(&fixture, &eligible).await;
    assert_eq!(
        control.reconcile_financial_hold(clear.clone()).await,
        HoldResult::AlreadyApplied
    );
    assert_eq!(fixture.stored(&created.id).await, eligible);
    assert_eq!(metered(&fixture, &eligible).await, released);

    let request = SandboxLifecycleCommand::revive(
        paused.id.clone(),
        paused.owner.clone(),
        layer2_core::now_rfc3339(),
        SandboxReviveCause::ExplicitRequest,
    );
    let (resume, stale) = tokio::join!(
        fixture.store.schedule_sandbox_lifecycle(request),
        control.reconcile_financial_hold(restriction),
    );
    assert!(matches!(
        resume.unwrap(),
        SandboxLifecycleCommandResult::Accepted(_)
    ));
    assert_eq!(stale, HoldResult::Superseded);
    let admitted = fixture.context(&created.id).await;
    fixture
        .backend()
        .lose_resume_pod_authority
        .store(true, Ordering::SeqCst);
    assert!(!fixture
        .worker(&image)
        .run_one(&created.id, SystemTime::now())
        .await
        .unwrap());
    let unchanged = fixture.stored(&created.id).await;
    assert_eq!(unchanged.status, SandboxStatus::Reviving);
    assert_eq!(
        unchanged
            .lifecycle
            .financial_hold
            .as_ref()
            .unwrap()
            .intent(),
        &clear
    );
    assert_eq!(physical_count(&fixture, "resume-pod-authority-lost"), 1);
    assert_eq!(physical_count(&fixture, "resume"), 0);
    let original = fixture.context(&created.id).await;
    assert_eq!(original.lease.op_id, admitted.lease.op_id);
    fixture.backend().lose_resume.store(true, Ordering::SeqCst);
    assert!(fixture
        .worker(&image)
        .run_one(&created.id, SystemTime::now())
        .await
        .unwrap());
    let retry = retry_context(&fixture, &original).await;
    assert_eq!(retry.lease.op_id, original.lease.op_id);
    let resumed = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    assert_eq!(physical_count(&fixture, "suspend"), 1);
    assert_eq!(physical_count(&fixture, "resume"), 1);
    assert_eq!(
        transition_count(
            &fixture,
            &resumed,
            SandboxStatus::Reviving,
            SandboxStatus::Active
        )
        .await,
        1
    );
    assert_eq!(resumed.lifecycle.home, paused.lifecycle.home);
    assert_eq!(
        resumed.lifecycle.financial_hold.as_ref().unwrap().intent(),
        &clear
    );
    let settled = metered(&fixture, &resumed).await;
    assert!(settled.0.allocation.cpu_millis > 0);
    assert_eq!(
        control.reconcile_financial_hold(clear).await,
        HoldResult::Superseded
    );
    assert_eq!(fixture.stored(&created.id).await, resumed);
    assert_eq!(metered(&fixture, &resumed).await, settled);
    fixture.finish().await;
}
