use super::*;
use crate::sandbox::funding::{
    lifecycle::LifecycleControl,
    standing_wire::{Action, FundingState, Reason},
};
use crate::sandbox::worker_tests::{
    native_fixture_image, physical_count, suspend_and_lose_reply, FencedNativeFixture,
};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::{store::SandboxEventStore, SandboxEventKind, SandboxStatus};
use mongodb::{bson::Document, Database};
use tokio::sync::{Barrier, Notify};

#[derive(Clone, Copy, Debug)]
enum Interruption {
    DeliveryClaim,
    HoldCas,
    PauseAdmission,
}

struct InterruptDelivery {
    store: Arc<MongoSandboxStore>,
    interruption: Interruption,
    interrupted: Notify,
}

#[async_trait::async_trait]
impl FundingControl for InterruptDelivery {
    async fn reconcile_financial_hold(&self, intent: HoldIntent) -> HoldResult {
        match self.interruption {
            Interruption::DeliveryClaim => {}
            Interruption::HoldCas => {
                self.store
                    .apply_financial_hold(
                        intent,
                        crate::sandbox::funding::standing::wall_ms().unwrap(),
                    )
                    .await
                    .unwrap()
                    .unwrap();
            }
            Interruption::PauseAdmission => {
                let operation_id = intent.delivery_key().unwrap().to_string();
                assert_eq!(
                    LifecycleControl(self.store.clone())
                        .reconcile_financial_hold(intent)
                        .await,
                    HoldResult::Accepted { operation_id }
                );
            }
        }
        self.interrupted.notify_one();
        std::future::pending().await
    }
}

async fn reopen(database: &Database) -> Arc<MongoSandboxStore> {
    let store = Arc::new(
        MongoSandboxStore::open(database.client(), database.name())
            .await
            .unwrap(),
    );
    store.install_sandbox_admission_routing_fixture().unwrap();
    store
}

async fn interrupt_delivery(
    producer: &StandingReconciler,
    store: Arc<MongoSandboxStore>,
    row: Record,
    interruption: Interruption,
) {
    let control = InterruptDelivery {
        store,
        interruption,
        interrupted: Notify::new(),
    };
    let now = row.retry_at;
    let delivery = producer.deliver(&control, row, u64::try_from(now).unwrap() * 1_000, now);
    tokio::pin!(delivery);
    tokio::select! {
        result = &mut delivery => panic!("{interruption:?}: delivery settled early: {result:?}"),
        result = tokio::time::timeout(Duration::from_secs(5), control.interrupted.notified()) => {
            result.unwrap_or_else(|_| panic!("{interruption:?}: delivery never reached the checkpoint"));
        }
    }
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn durable_standing_delivery_resumes_hold_and_acknowledges_one_completed_pause() {
    let mut fixture = FencedNativeFixture::new().await;
    let image = native_fixture_image();
    let created = fixture.create_without_bootstrap_agents().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: active.owner.to_string(),
        kind: OwnerKind::User,
    };
    let wall = crate::sandbox::funding::standing::wall_ms().unwrap();
    let now = i64::try_from(wall / 1_000).unwrap();
    let mut body = standing(&owner, wall, wall + 90_000);
    body.funding_state = FundingState::Restricted;
    body.reason_code = Reason::BufferExceeded;
    body.allowed_actions = vec![
        Action::ReadHistory,
        Action::DownloadFiles,
        Action::DeleteSandbox,
        Action::TopUp,
    ];
    let replies = Arc::new(SyncMutex::new(VecDeque::from([body])));
    let (authority, server) = standing_server(&fixture.store, &owner, replies.clone()).await;
    authority.refresh(&owner, None).await.unwrap();
    let (_, observed) = authority.refresh_if_due(&owner, true).await.unwrap();
    let producer = StandingReconciler::new(Arc::new(NoopFundingAdapter), authority.clone(), None);
    producer
        .stage(&active.id, &observed.unwrap(), now)
        .await
        .unwrap();
    let records = producer.records();
    let staged = intent::load(&records, &active.id).await.unwrap().unwrap();
    let intent = staged.current.clone();
    let operation = intent.delivery_key().unwrap().to_string();
    interrupt_delivery(
        &producer,
        fixture.store.clone(),
        staged,
        Interruption::DeliveryClaim,
    )
    .await;
    assert_eq!(fixture.stored(&active.id).await, active);
    let claimed = intent::load(&records, &active.id).await.unwrap().unwrap();
    assert_eq!(claimed.current.delivery_key(), intent.delivery_key());
    assert_eq!(claimed.attempts, 1);
    assert_eq!(claimed.delivery.result, None);
    drop(producer);
    drop(authority);
    server.abort();

    let database = fixture.database();
    let reopened = reopen(&database).await;
    let (authority, server) = standing_server(&reopened, &owner, replies.clone()).await;
    let producer = StandingReconciler::new(Arc::new(NoopFundingAdapter), authority, None);
    interrupt_delivery(&producer, reopened.clone(), claimed, Interruption::HoldCas).await;
    let held = reopened.get_sandbox(&active.id).await.unwrap().unwrap();
    assert!(held.has_financial_hold());
    assert_eq!(held.revision, active.revision + 1);
    assert!(held.in_flight_operation().is_none());
    let after_hold = intent::load(&producer.records(), &active.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_hold.attempts, 2);
    assert_eq!(after_hold.delivery.result, None);
    drop(producer);
    server.abort();

    let reopened = reopen(&database).await;
    let (authority, server) = standing_server(&reopened, &owner, replies.clone()).await;
    let producer = StandingReconciler::new(Arc::new(NoopFundingAdapter), authority, None);
    interrupt_delivery(
        &producer,
        reopened.clone(),
        after_hold,
        Interruption::PauseAdmission,
    )
    .await;
    drop(producer);
    server.abort();
    let pausing = reopened.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(pausing.in_flight_operation().unwrap().op_id, operation);
    let before_ack = intent::load(&records, &active.id).await.unwrap().unwrap();
    assert_eq!(before_ack.attempts, 3);
    assert_eq!(before_ack.delivery.result, None);

    fixture.store = reopened;
    suspend_and_lose_reply(&fixture, &active.id, &image).await;
    let after_suspend = fixture.stored(&active.id).await;
    assert_eq!(after_suspend.status, SandboxStatus::Pausing);
    assert_eq!(
        after_suspend.in_flight_operation().unwrap().op_id,
        operation
    );
    assert_eq!(physical_count(&fixture, "suspend"), 1);

    fixture.store = reopen(&database).await;
    let paused = fixture
        .drive(&active.id, SandboxStatus::Paused, &image)
        .await;
    assert_eq!(paused.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        paused.lifecycle.financial_hold.as_ref().unwrap().intent(),
        &intent
    );
    assert_eq!(physical_count(&fixture, "suspend"), 1);

    let usage = database.collection::<Document>("sandbox_usage");
    let metered = usage
        .find_one(doc! {"_id": paused.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let usage_events = database.collection::<Document>("sandbox_usage_events");
    let filter = doc! {"sandbox_id": paused.id.as_str()};
    let count = usage_events.count_documents(filter.clone()).await.unwrap();
    assert_eq!(
        usage_events
            .count_documents(doc! {
                "sandbox_id": paused.id.as_str(),
                "record.allocation.cpu_millis": {"$gt": 0},
                "record.next_allocation.cpu_millis": 0,
            })
            .await
            .unwrap(),
        1
    );

    let first = reopen(&database).await;
    let peer = reopen(&database).await;
    let (authority_a, server_a) = standing_server(&first, &owner, replies.clone()).await;
    let (authority_b, server_b) = standing_server(&peer, &owner, replies).await;
    let recovery_a = StandingReconciler::new(Arc::new(NoopFundingAdapter), authority_a, None);
    let recovery_b = StandingReconciler::new(Arc::new(NoopFundingAdapter), authority_b, None);
    let control_a = LifecycleControl(first.clone());
    let control_b = LifecycleControl(peer);
    let retry = before_ack.retry_at;
    let retry_ms = u64::try_from(retry).unwrap() * 1_000;
    let barrier = Barrier::new(2);
    let (left, right) = tokio::join!(
        async {
            let pending = before_ack.clone();
            barrier.wait().await;
            recovery_a
                .deliver(&control_a, pending, retry_ms, retry)
                .await
        },
        async {
            let pending = before_ack.clone();
            barrier.wait().await;
            recovery_b
                .deliver(&control_b, pending, retry_ms, retry)
                .await
        },
    );
    left.unwrap();
    right.unwrap();
    let acknowledged = intent::load(&records, &active.id).await.unwrap().unwrap();
    assert_eq!(acknowledged.current.delivery_key(), intent.delivery_key());
    assert_eq!(
        acknowledged.delivery.result,
        Some(HoldResult::AlreadyApplied)
    );
    assert_eq!(acknowledged.attempts, 4);
    assert_eq!(
        first.get_sandbox(&paused.id).await.unwrap().unwrap(),
        paused
    );
    assert_eq!(physical_count(&fixture, "suspend"), 1);
    assert_eq!(
        usage
            .find_one(doc! {"_id": paused.id.as_str()})
            .await
            .unwrap(),
        Some(metered)
    );
    assert_eq!(usage_events.count_documents(filter).await.unwrap(), count);
    let events = first.sandbox_events(&active.id, 0, 100).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                event.kind,
                SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Pausing,
                    to: SandboxStatus::Paused
                }
            ))
            .count(),
        1
    );
    server_a.abort();
    server_b.abort();
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn durable_standing_expiry_rebases_after_an_unrelated_parent_revision() {
    let fixture = FencedNativeFixture::new().await;
    let image = native_fixture_image();
    let created = fixture.create_without_bootstrap_agents().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let paused = fixture.pause(&active).await;
    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: paused.owner.to_string(),
        kind: OwnerKind::User,
    };
    let wall = crate::sandbox::funding::standing::wall_ms().unwrap();
    let expiry_at = wall + 5_000;
    let now = i64::try_from(wall / 1_000).unwrap();
    let replies = Arc::new(SyncMutex::new(VecDeque::from([standing(
        &owner, wall, expiry_at,
    )])));
    let (authority, server) = standing_server(&fixture.store, &owner, replies.clone()).await;
    authority.refresh(&owner, None).await.unwrap();
    let (_, observed) = authority.refresh_if_due(&owner, true).await.unwrap();
    let producer = StandingReconciler::new(Arc::new(NoopFundingAdapter), authority.clone(), None);
    producer
        .stage(&paused.id, &observed.unwrap(), now)
        .await
        .unwrap();
    let control = LifecycleControl(fixture.store.clone());
    let records = producer.records();
    let clear = intent::load(&records, &paused.id).await.unwrap().unwrap();
    producer.deliver(&control, clear, wall, now).await.unwrap();
    let mut renamed = fixture.stored(&paused.id).await;
    assert_eq!(renamed.revision, paused.revision + 1);
    assert!(!renamed.has_financial_hold());
    renamed.name = "Renamed Sandbox fixture".into();
    let old_revision = renamed.revision;
    renamed.revision += 1;
    fixture
        .store
        .save_sandbox(old_revision, renamed.clone())
        .await
        .unwrap();
    let expected = renamed
        .lifecycle
        .financial_hold
        .as_ref()
        .unwrap()
        .intent()
        .expired_lease(expiry_at)
        .unwrap();
    let wait_ms = expiry_at.saturating_sub(crate::sandbox::funding::standing::wall_ms().unwrap());
    tokio::time::sleep(Duration::from_millis(wait_ms)).await;
    let retry_at = i64::try_from(expiry_at.div_ceil(1_000)).unwrap();
    drop(producer);
    drop(authority);
    server.abort();
    let restarted_store = reopen(&fixture.database()).await;
    let (authority, server) = standing_server(&restarted_store, &owner, replies).await;
    let restarted = StandingReconciler::new(Arc::new(NoopFundingAdapter), authority, None);
    let control = LifecycleControl(restarted_store);
    let due = intent::load(&records, &paused.id).await.unwrap().unwrap();
    restarted
        .deliver(&control, due, expiry_at, retry_at)
        .await
        .unwrap();

    let acknowledged = intent::load(&records, &paused.id).await.unwrap().unwrap();
    assert_eq!(
        acknowledged.delivery.action,
        expected.identity().unwrap().action.name()
    );
    assert_eq!(
        acknowledged.delivery.result,
        Some(HoldResult::AlreadyApplied)
    );
    let expired = fixture.stored(&paused.id).await;
    let hold = expired.lifecycle.financial_hold.as_ref().unwrap();
    assert!(expired.has_financial_hold());
    assert_eq!(hold.intent().delivery_key(), expected.delivery_key());
    assert_eq!(hold.intent().expected_sandbox_revision, renamed.revision);
    assert_eq!(expired.name, renamed.name);
    assert_eq!(expired.lifecycle.home, paused.lifecycle.home);
    assert!(expired.in_flight_operation().is_none());
    assert_eq!(physical_count(&fixture, "suspend"), 1);
    server.abort();
    fixture.finish().await;
}
