use std::{collections::VecDeque, sync::Mutex as SyncMutex};

use layer2_core::sandbox::financial_admission::hold::{HoldAction, HoldIntent};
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c6_delivery_revalidates_owner_runtime_sandbox_revision_and_account_revision() {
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

    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: sandbox.owner.to_string(),
        kind: OwnerKind::User,
    };
    let now = crate::sandbox::funding::standing::wall_ms().unwrap();
    let foreign_owner = OwnerRef {
        subject: "synthetic-foreign-owner".into(),
        ..owner.clone()
    };
    let current = standing(&owner, now, now + 90_000);
    let foreign = standing(&foreign_owner, now, now + 90_000);
    let replies = Arc::new(SyncMutex::new(VecDeque::from([current, foreign])));
    let (authority, server) = standing_server(&store, &owner, replies).await;
    authority.refresh(&owner, None).await.unwrap();
    authority.refresh(&foreign_owner, None).await.unwrap();
    let (_, observation) = authority
        .refresh_if_due(&sandbox.owner, true)
        .await
        .unwrap();
    let intent = observation.unwrap().hold_for(&sandbox, now).unwrap();
    let reference = ObservationRef {
        account_record_id: identity(&owner),
        observed_at_ms: Decimal(now),
    };
    let foreign_intent = HoldIntent {
        owner: SubjectId::new(&foreign_owner.subject),
        ..intent.clone()
    };
    let foreign_reference = ObservationRef {
        account_record_id: identity(&foreign_owner),
        observed_at_ms: Decimal(now),
    };
    assert!(authority
        .is_current_hold(
            &foreign_reference.account_record_id,
            foreign_reference.observed_at_ms,
            &foreign_intent,
        )
        .await
        .unwrap());
    let worker = StandingReconciler::new(Arc::new(NoopFundingAdapter), authority, None);
    let records = worker.records();
    let control = RecordingControl::default();
    let now_secs = i64::try_from(now / 1000).unwrap();

    for (label, outdated, outdated_ref) in [
        (
            "account reference owner",
            HoldIntent {
                owner: SubjectId::new("synthetic-other-owner"),
                ..intent.clone()
            },
            reference.clone(),
        ),
        ("runtime owner", foreign_intent, foreign_reference),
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
