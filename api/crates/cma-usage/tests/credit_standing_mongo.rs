#![cfg(feature = "reporting")]

use cma_usage::credit_standing::{
    low_checkpoint, must_pause, CreditStanding, CreditStandingStore, CreditState, StandingEvidence,
    StandingRead, StandingUpdate, CREDIT_STANDING_COLLECTION,
};
use mongodb::{bson::Document, options::ReadConcern, Client};

const PAYER: &str = "payer-fixture";
const ISSUER: &str = "https://identity.example";
const SERVICE: &str = "fixture-service";

fn evidence(revision: u64, state: CreditState, low: bool) -> StandingEvidence {
    StandingEvidence {
        revision,
        observed_at_ms: 1_000,
        valid_until_ms: 31_000,
        state,
        low,
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let first = Client::with_uri_str(&uri).await.unwrap();
    let second = Client::with_uri_str(&uri).await.unwrap();
    let database = format!("credit_standing_{}", uuid::Uuid::new_v4().simple());
    let database_a = first.database(&database);
    let database_b = second.database(&database);
    database_a
        .collection::<Document>(CREDIT_STANDING_COLLECTION)
        .create_index(CreditStandingStore::low_owner_index())
        .await
        .unwrap();
    database_a
        .collection::<Document>(CREDIT_STANDING_COLLECTION)
        .create_index(CreditStandingStore::pending_owner_index())
        .await
        .unwrap();
    let writer = CreditStandingStore::new(&database_a, ISSUER.into(), SERVICE.into());
    let replica = CreditStandingStore::new(&database_b, ISSUER.into(), SERVICE.into());

    let seven = evidence(7, CreditState::Restricted, true);
    let StandingUpdate::Stored(restricted) =
        writer.record_answer(PAYER, seven, 2_000).await.unwrap()
    else {
        panic!("accept revision 7");
    };
    let mut stop = first.start_session().await.unwrap();
    stop.start_transaction()
        .read_concern(ReadConcern::snapshot())
        .await
        .unwrap();
    assert_eq!(
        writer.read_in_session(&mut stop, PAYER).await.unwrap(),
        restricted
    );
    assert!(writer
        .fence_credit_stop_in_session(&mut stop, PAYER, StandingRead::Refreshed(restricted), 2_000)
        .await
        .unwrap());
    stop.commit_transaction().await.unwrap();

    let low = replica.low_owner_page("", 2_000).await.unwrap();
    assert_eq!(low.owners.len(), 1);
    assert_eq!(low.owners[0].payer, PAYER);
    assert_eq!(low.owners[0].valid_until_ms, 31_000);

    assert_eq!(
        replica
            .record_hint(PAYER, 8)
            .await
            .unwrap()
            .highest_revision,
        8
    );
    let held = writer.read(PAYER).await.unwrap();
    assert_eq!(
        replica.pending_owner_page("").await.unwrap().payers,
        [PAYER]
    );
    assert_eq!(
        held,
        CreditStanding {
            highest_revision: 8,
            last: Some(seven)
        }
    );
    assert!(!low_checkpoint(held, 2_000));
    assert!(!must_pause(true, StandingRead::Unknown(held), 2_000));
    assert_eq!(
        writer.record_answer(PAYER, seven, 2_000).await.unwrap(),
        StandingUpdate::Stale
    );

    let eight = evidence(8, CreditState::Normal, false);
    let StandingUpdate::Stored(normal) = replica.record_answer(PAYER, eight, 2_000).await.unwrap()
    else {
        panic!("accept revision 8");
    };
    stop.start_transaction()
        .read_concern(ReadConcern::snapshot())
        .await
        .unwrap();
    assert!(!writer
        .fence_credit_stop_in_session(&mut stop, PAYER, StandingRead::Refreshed(restricted), 2_000)
        .await
        .unwrap());
    stop.abort_transaction().await.unwrap();
    assert_eq!(writer.read(PAYER).await.unwrap(), normal);
    assert!(writer
        .low_owner_page("", 2_000)
        .await
        .unwrap()
        .owners
        .is_empty());
    assert!(replica
        .pending_owner_page("")
        .await
        .unwrap()
        .payers
        .is_empty());
    stop.start_transaction()
        .read_concern(ReadConcern::snapshot())
        .await
        .unwrap();
    assert_eq!(
        writer
            .record_hint_in_session(&mut stop, PAYER, 9)
            .await
            .unwrap()
            .highest_revision,
        9
    );
    assert_eq!(replica.read(PAYER).await.unwrap(), normal);
    stop.abort_transaction().await.unwrap();
    assert!(replica
        .pending_owner_page("")
        .await
        .unwrap()
        .payers
        .is_empty());

    stop.start_transaction()
        .read_concern(ReadConcern::snapshot())
        .await
        .unwrap();
    writer
        .record_hint_in_session(&mut stop, PAYER, 9)
        .await
        .unwrap();
    assert!(matches!(
        writer
            .record_answer_in_session(
                &mut stop,
                PAYER,
                evidence(9, CreditState::Restricted, true),
                2_000
            )
            .await
            .unwrap(),
        StandingUpdate::Stored(_)
    ));
    assert_eq!(replica.read(PAYER).await.unwrap(), normal);
    stop.commit_transaction().await.unwrap();
    let latest = replica.read(PAYER).await.unwrap();
    assert_eq!(latest.highest_revision, 9);
    assert_eq!(latest.last.unwrap().state, CreditState::Restricted);
    database_a.drop().await.unwrap();
}
