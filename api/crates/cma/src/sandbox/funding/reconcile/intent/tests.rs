use layer2_core::{
    sandbox::financial_admission::hold::{DesiredHold, HoldReason},
    SubjectId,
};
use mongodb::Client;

use super::*;

fn eligible(generation: u64, deadline: u64, observed: u64) -> Record {
    Record::new(
        HoldIntent {
            sandbox_id: SandboxId("sbx_synthetic_intent".into()),
            owner: SubjectId::new("synthetic-owner"),
            runtime_generation: generation,
            expected_sandbox_revision: generation + 5,
            account_ref: "synthetic-account".into(),
            standing_revision: 42,
            policy_version: "synthetic-policy".into(),
            desired: DesiredHold::Eligible,
            reason: HoldReason::Cleared,
            valid_until_ms: deadline,
        },
        ObservationRef {
            account_record_id: doc! {"subject": "synthetic-owner"},
            observed_at_ms: Decimal(observed),
        },
        60,
    )
    .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c6_intent_mongo_cas_drops_late_expiry_ack_after_renewal() {
    let client = Client::with_uri_str(
        std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required"),
    )
    .await
    .unwrap();
    let name = format!("cma_c6_cas_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let store = crate::store::MongoSandboxStore::open(&client, &name)
        .await
        .unwrap();
    let records = store.sandbox_standing_records().clone_with_type::<Record>();
    let mut initial = eligible(1, 90_000, 60_000);
    let id = initial.current.sandbox_id.clone();
    assert!(save(&records, &mut initial).await.unwrap());
    let mut expiry = load(&records, &id).await.unwrap().unwrap();
    assert_eq!(
        expiry
            .due(90_000, 90)
            .unwrap()
            .unwrap()
            .identity()
            .unwrap()
            .action,
        HoldAction::ExpireLease(90_000)
    );
    assert!(save(&records, &mut expiry).await.unwrap());

    let mut renewal = load(&records, &id).await.unwrap().unwrap();
    assert!(renewal.stage(eligible(1, 120_000, 90_000)).unwrap());
    assert!(save(&records, &mut renewal).await.unwrap());
    expiry.acknowledge(HoldResult::Accepted {
        operation_id: "obsolete-expiry".into(),
    });
    assert!(!save(&records, &mut expiry).await.unwrap());

    let latest = load(&records, &id).await.unwrap().unwrap();
    assert_eq!(latest.current.valid_until_ms, 120_000);
    assert_eq!(latest.delivery.action, "clear");
    assert_eq!(latest.delivery.result, None);
    let mut replacement = latest;
    assert!(replacement.stage(eligible(2, 120_000, 90_000)).unwrap());
    assert!(matches!(
        replacement.stage(eligible(1, 120_000, 90_000)),
        Err(FundingError::Conflict)
    ));
    database.drop().await.unwrap();
}
