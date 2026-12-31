use std::{collections::BTreeSet, error::Error};

use cma_core_store::outbox_debt_storage::{DebtWriteOp, RetireDebtPlanContext, WriterError};
use mongodb::{bson::doc, error::Error as MongoError};

#[test]
fn retirement_debt_storage_keeps_exact_evidence() {
    let parent = doc! {"_id": "sandbox", "op_fence": 7i64};
    let guard = doc! {"_id": "mint", "status": "guard_pending"};
    let known = BTreeSet::from(["mint".to_owned(), "release".to_owned()]);
    let context = RetireDebtPlanContext {
        parent: Some(&parent),
        guard_row: Some(&guard),
        known_debt_ids: Some(&known),
    };
    assert!(std::ptr::eq(context.parent.unwrap(), &parent));
    assert!(std::ptr::eq(context.guard_row.unwrap(), &guard));
    assert!(std::ptr::eq(context.known_debt_ids.unwrap(), &known));
    let absent = RetireDebtPlanContext::default();
    assert_eq!(absent.parent, None);
    assert_eq!(absent.guard_row, None);
    assert_eq!(absent.known_debt_ids, None);

    let exact = DebtWriteOp::UpdateMatchedOne {
        filter: doc! {"_id": "mint", "op_fence": 7i64},
        update: doc! {"$set": {"status": "pending"}},
    };
    let DebtWriteOp::UpdateMatchedOne { filter, update } = exact else {
        panic!("expected a matched write");
    };
    assert_eq!(filter, doc! {"_id": "mint", "op_fence": 7i64});
    assert_eq!(update, doc! {"$set": {"status": "pending"}});
}

#[test]
fn outbox_writer_error_keeps_failure_text_and_driver_detail() {
    for (error, text) in [
        (
            WriterError::Invalid("lifecycle fence"),
            "outbox identity or payload is invalid: lifecycle fence",
        ),
        (WriterError::StaleFence, "outbox origin fence changed"),
        (
            WriterError::Superseded,
            "outbox origin or phase was superseded",
        ),
        (WriterError::Missing, "exact outbox row is missing"),
        (
            WriterError::DuplicateConflict,
            "outbox immutable identity conflicts with the existing row",
        ),
    ] {
        assert_eq!(error.to_string(), text);
        assert!(error.source().is_none());
    }

    #[derive(Debug, PartialEq)]
    struct OriginalDriverDetail(u64);
    let driver = MongoError::custom(OriginalDriverDetail(7));
    let text = driver.to_string();
    let error = WriterError::from(driver);
    assert_eq!(error.to_string(), text);
    let WriterError::Mongo(cause) = error else {
        panic!("expected the original driver failure");
    };
    assert_eq!(
        cause.get_custom::<OriginalDriverDetail>(),
        Some(&OriginalDriverDetail(7))
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn finished_claim_write_uses_original_session() {
    use std::net::IpAddr;

    use cma_core_store::{
        outbox_debt_storage::write_finished_claim, outbox_effect_match::finish_claim_filter,
    };
    use cma_kit_mongo::session::start_snapshot_transaction;
    use mongodb::{
        bson::Document,
        options::{ClientOptions, ServerAddress},
    };

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("replica-set fixture URI");
    let options = ClientOptions::parse(uri).await.unwrap();
    assert!(options.direct_connection == Some(true) && options.credential.is_none());
    assert!(matches!(
        options.hosts.as_slice(),
        [ServerAddress::Tcp { host, .. }] if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    ));
    let client = mongodb::Client::with_options(options).unwrap();
    let db = client.database(&format!("outbox_finish_{}", uuid::Uuid::new_v4().simple()));
    let rows = db.collection::<Document>("outbox_debts");

    let original = doc! {
        "_id": "debt",
        "status": "pending",
        "claim_revision": 7_i64,
        "claim": {"member": "worker", "expires_at_ms": i64::MAX},
        "attempts": 3_i64,
    };
    rows.insert_one(&original).await.unwrap();
    let filter = finish_claim_filter("debt", 7, &original, &["attempts"]);
    let update = doc! {"$set":{"status":"settled"},"$unset":{"claim":""}};
    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    let matched =
        write_finished_claim(&rows, filter.clone(), update.clone(), Some(&mut session)).await;
    let undisclosed = rows.find_one(doc! {"_id":"debt"}).await;
    session.abort_transaction().await.unwrap();

    let published = write_finished_claim(&rows, filter.clone(), update.clone(), None).await;
    let repeated = write_finished_claim(&rows, filter, update, None).await;
    let current = rows.find_one(doc! {"_id":"debt"}).await;
    db.drop().await.unwrap();

    assert_eq!(matched.unwrap(), 1);
    assert_eq!(undisclosed.unwrap(), Some(original));
    assert_eq!(published.unwrap(), 1);
    assert_eq!(repeated.unwrap(), 0);
    let current = current.unwrap().unwrap();
    assert_eq!(current.get_str("status").unwrap(), "settled");
    assert!(!current.contains_key("claim"));
}
