use super::*;
use crate::store::sandbox_mongo::start_transaction;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn the_staged_mint_requires_the_exact_record_and_scalar_key() {
    let (db, _) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let rows = db.collection::<Document>(sandbox_credentials::issuance::COLLECTION);
    let retained = doc! {"state": "unknown", "request_digest": "request"};
    let mut session = db.client().start_session().await.unwrap();
    for (version, record, staged, expected) in [
        (Bson::Int64(1), retained.clone(), Bson::from("key"), true),
        (Bson::Int32(1), retained.clone(), Bson::from("key"), false),
        (
            Bson::Int64(1),
            retained.clone(),
            Bson::Array(vec![Bson::from("key")]),
            false,
        ),
        (
            Bson::Int64(1),
            doc! {"state": "unknown", "request_digest": "foreign"},
            Bson::from("key"),
            false,
        ),
    ] {
        start_transaction(&mut session).await.unwrap();
        rows.insert_one(doc! {
            "_id": "staged-mint", "document_schema_version": version, "record": record,
            (LATE_PROVIDER_KEY): staged,
        })
        .session(&mut session)
        .await
        .unwrap();
        assert_eq!(
            staged_issuance_is_retained(&db, &mut session, "staged-mint", &retained, "key")
                .await
                .unwrap(),
            expected
        );
        session.abort_transaction().await.unwrap();
    }
    db.drop().await.unwrap();
}
