use std::{collections::VecDeque, sync::Mutex as SyncMutex};

use layer2_core::{
    sandbox::financial_admission::hold::{HoldAction, HoldIntent},
    SubjectId,
};
use mongodb::{bson::doc, Client};

use super::*;
use crate::sandbox::funding::{
    financial_authority::{
        golden::reconciler::{standing, standing_server},
        identity,
    },
    standing_wire::{Decimal, OwnerKind, OwnerRef},
    NoopFundingAdapter,
};

#[derive(Default)]
struct RecordingControl(SyncMutex<Vec<HoldIntent>>);

#[async_trait::async_trait]
impl FundingControl for RecordingControl {
    async fn reconcile_financial_hold(&self, intent: HoldIntent) -> HoldResult {
        self.0.lock().unwrap().push(intent);
        HoldResult::AlreadyApplied
    }
}

async fn delivery_fixture() -> (
    Client,
    String,
    Arc<crate::store::MongoSandboxStore>,
    Sandbox,
) {
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("cma_c6_delivery_fences_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(
        crate::store::MongoSandboxStore::open(&client, &name)
            .await
            .unwrap(),
    );
    let mut sandbox = crate::sandbox::funding::tests::sandbox();
    sandbox.revision = 1;
    sandbox.runtime.as_mut().unwrap().provision_generation = Some(1);
    store.create_sandbox(sandbox.clone()).await.unwrap();
    (client, name, store, sandbox)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c6_delivery_revalidates_owner_runtime_sandbox_revision_and_account_revision() {
    let (client, name, store, sandbox) = delivery_fixture().await;

    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: sandbox.owner.to_string(),
        kind: OwnerKind::User,
    };
    let now = crate::sandbox::funding::standing::wall_ms().unwrap();
    let current = standing(&owner, now, now + 90_000);
    let replies = Arc::new(SyncMutex::new(VecDeque::from([current])));
    let (authority, server) = standing_server(&store, &owner, replies.clone()).await;
    authority.refresh(&owner, None).await.unwrap();
    let (_, observation) = authority
        .refresh_if_due(&owner, true)
        .await
        .unwrap();
    let intent = observation.unwrap().hold_for(&sandbox, now).unwrap();
    let reference = ObservationRef {
        account_record_id: identity(&owner),
        observed_at_ms: Decimal(now),
    };
    let foreign = OwnerRef {
        subject: "synthetic-other-owner".into(),
        ..owner.clone()
    };
    let mut foreign_standing = standing(&foreign, now, now + 90_000);
    foreign_standing.account_ref = "synthetic-other-account".into();
    let foreign_intent = HoldIntent {
        owner: SubjectId::new(&foreign.subject),
        account_ref: foreign_standing.account_ref.clone(),
        ..intent.clone()
    };
    let foreign_reference = ObservationRef {
        account_record_id: identity(&foreign),
        observed_at_ms: foreign_standing.observed_at_ms,
    };
    replies.lock().unwrap().push_back(foreign_standing);
    authority.refresh(&foreign, None).await.unwrap();
    assert_ne!(foreign_intent.owner, sandbox.owner);
    assert!(authority
        .is_current_hold(
            &foreign_reference.account_record_id,
            foreign_reference.observed_at_ms,
            &foreign_intent,
        )
        .await
        .unwrap());

    let organization = OwnerRef {
        kind: OwnerKind::Organization,
        ..owner.clone()
    };
    let mut organization_standing = standing(&organization, now, now + 90_000);
    organization_standing.account_ref = "synthetic-other-kind-account".into();
    let wrong_kind_intent = HoldIntent {
        account_ref: organization_standing.account_ref.clone(),
        ..intent.clone()
    };
    let wrong_kind_reference = ObservationRef {
        account_record_id: identity(&organization),
        observed_at_ms: organization_standing.observed_at_ms,
    };
    replies.lock().unwrap().push_back(organization_standing);
    authority.refresh(&organization, None).await.unwrap();
    assert!(wrong_kind_intent.matches_runtime(&sandbox, &wrong_kind_intent, now));
    assert!(authority
        .is_current_hold(
            &wrong_kind_reference.account_record_id,
            wrong_kind_reference.observed_at_ms,
            &wrong_kind_intent,
        )
        .await
        .unwrap());

    let worker = StandingReconciler::new(Arc::new(NoopFundingAdapter), authority, None);
    let records = worker.records();
    let control = RecordingControl::default();
    let now_secs = i64::try_from(now / 1000).unwrap();

    for (label, outdated, outdated_ref) in [
        (
            "account reference mismatch",
            HoldIntent {
                owner: SubjectId::new("synthetic-other-owner"),
                ..intent.clone()
            },
            reference.clone(),
        ),
        (
            "runtime generation",
            HoldIntent {
                runtime_generation: 2,
                ..intent.clone()
            },
            reference.clone(),
        ),
        (
            "Sandbox revision",
            HoldIntent {
                expected_sandbox_revision: sandbox.revision + 1,
                ..intent.clone()
            },
            reference.clone(),
        ),
        (
            "standing revision",
            HoldIntent {
                standing_revision: intent.standing_revision - 1,
                ..intent.clone()
            },
            reference.clone(),
        ),
        (
            "account observation",
            intent.clone(),
            ObservationRef {
                observed_at_ms: Decimal(now - 1),
                ..reference.clone()
            },
        ),
        ("runtime owner mismatch", foreign_intent, foreign_reference),
        (
            "runtime owner kind mismatch",
            wrong_kind_intent,
            wrong_kind_reference,
        ),
        ("current", intent.clone(), reference),
    ] {
        let mut record = Record::new(outdated, outdated_ref, now_secs).unwrap();
        assert!(intent::save(&records, &mut record).await.unwrap());
        worker
            .deliver(&control, record, now, now_secs)
            .await
            .unwrap();
        let delivered = intent::load(&records, &sandbox.id).await.unwrap().unwrap();
        let expected = if label == "current" {
            HoldResult::AlreadyApplied
        } else {
            HoldResult::Superseded
        };
        assert_eq!(delivered.delivery.result, Some(expected), "{label}");
        assert_eq!(
            control.0.lock().unwrap().len(),
            usize::from(label == "current"),
            "{label}"
        );
        assert_eq!(
            records
                .delete_one(doc! { "_id": { "funding_intent_v2": sandbox.id.as_str() } })
                .await
                .unwrap()
                .deleted_count,
            1
        );
    }

    assert_eq!(
        control.0.lock().unwrap()[0].identity().unwrap().action,
        HoldAction::Clear
    );
    assert_eq!(store.get_sandbox(&sandbox.id).await.unwrap(), Some(sandbox));
    server.abort();
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c6_unacknowledged_sixth_attempt_stops_delivery_until_lease_renewal() {
    let (client, name, store, sandbox) = delivery_fixture().await;
    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: sandbox.owner.to_string(),
        kind: OwnerKind::User,
    };
    let now_ms = crate::sandbox::funding::standing::wall_ms().unwrap();
    let now = i64::try_from(now_ms / 1_000).unwrap();
    let first = standing(&owner, now_ms, now_ms + 90_000);
    let renewed = standing(&owner, now_ms + 1, now_ms + 110_000);
    let replies = Arc::new(SyncMutex::new(VecDeque::from([first, renewed.clone()])));
    let (authority, server) = standing_server(&store, &owner, replies).await;
    authority.refresh(&owner, None).await.unwrap();
    let (_, observation) = authority
        .refresh_if_due(&owner, true)
        .await
        .unwrap();
    let observation = observation.unwrap();

    let worker = StandingReconciler::new(Arc::new(NoopFundingAdapter), authority.clone(), None);
    worker.stage(&sandbox.id, &observation, now).await.unwrap();
    let records = worker.records();
    let mut attempt = intent::load(&records, &sandbox.id).await.unwrap().unwrap();
    let delivery_key = attempt.current.delivery_key();
    assert!(delivery_key.is_some());
    attempt.attempts = 5;
    attempt.acknowledge(HoldResult::Retryable);
    assert_eq!(
        attempt.due(now_ms, now).unwrap().unwrap().delivery_key(),
        delivery_key
    );
    assert_eq!(attempt.attempts, 6);
    let retry_at = attempt.retry_at;
    assert_eq!(retry_at, now + 64);
    assert!(intent::save(&records, &mut attempt).await.unwrap());
    drop(worker);

    // Recover the write made before delivery could acknowledge the sixth attempt.
    let restarted = StandingReconciler::new(Arc::new(NoopFundingAdapter), authority.clone(), None);
    let records = restarted.records();
    let pending = intent::load(&records, &sandbox.id).await.unwrap().unwrap();
    assert_eq!(pending.attempts, 6);
    assert_eq!(pending.delivery.result, Some(HoldResult::Retryable));
    let retry_at_ms = retry_at as u64 * 1_000;
    assert!(retry_at_ms < pending.current.valid_until_ms);
    let control = RecordingControl::default();
    restarted
        .deliver(&control, pending, retry_at_ms, retry_at)
        .await
        .unwrap();
    assert!(control.0.lock().unwrap().is_empty(), "no seventh delivery");
    let exhausted = intent::load(&records, &sandbox.id).await.unwrap().unwrap();
    assert_eq!(exhausted.attempts, 6);
    assert_eq!(
        exhausted.retry_at,
        exhausted.current.valid_until_ms.div_ceil(1_000) as i64
    );
    assert_eq!(exhausted.delivery.result, Some(HoldResult::Retryable));

    authority.refresh(&owner, None).await.unwrap();
    let (_, observation) = authority
        .refresh_if_due(&owner, true)
        .await
        .unwrap();
    restarted
        .stage(&sandbox.id, &observation.unwrap(), retry_at)
        .await
        .unwrap();
    let reopened = intent::load(&records, &sandbox.id).await.unwrap().unwrap();
    assert_eq!(reopened.attempts, 0);
    restarted
        .deliver(&control, reopened, retry_at_ms, retry_at)
        .await
        .unwrap();
    let applied = intent::load(&records, &sandbox.id).await.unwrap().unwrap();
    assert_eq!(applied.delivery.result, Some(HoldResult::AlreadyApplied));
    {
        let calls = control.0.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].delivery_key(), delivery_key);
        assert_eq!(calls[0].valid_until_ms, renewed.valid_until_ms.0);
    }
    server.abort();
    client.database(&name).drop().await.unwrap();
}
