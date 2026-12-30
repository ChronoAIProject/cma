use super::*;
use mongodb::Client;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_owner_scan_pages_distinct_payers_and_rediscovers_late_activation() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = Client::with_uri_str(uri).await.unwrap();
    let name = format!("credit_owner_scan_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();

    // This query uses the indexed envelope only, so seed those fields directly.
    let mut rows = (0..101)
        .map(|n| {
            let id = format!("alpha-{n:03}");
            doc! { "_id": &id, "name": &id, "owner": "alpha", "status": "active" }
        })
        .collect::<Vec<_>>();
    rows.extend([
        doc! { "_id": "bad-owner-0", "name": "bad-owner-0", "owner": ["aaa"], "status": "active" },
        doc! { "_id": "bravo-0", "name": "bravo-0", "owner": "bravo", "status": "active", "retired_at": Bson::Null },
        doc! { "_id": "aardvark-0", "name": "aardvark-0", "owner": "aardvark", "status": "reviving" },
        doc! { "_id": "charlie-0", "name": "charlie-0", "owner": "charlie", "status": "paused" },
        doc! { "_id": "delta-0", "name": "delta-0", "owner": "delta", "status": "active", "retired_at": "2026-12-30T00:00:00Z" },
    ]);
    store.sandboxes.insert_many(rows).await.unwrap();

    let (first, cursor) = store.active_credit_owner_page("").await.unwrap();
    assert_eq!(first, vec![SubjectId::new("alpha")]);
    assert_eq!(cursor.as_deref(), Some("alpha"));

    let activated = store
        .sandboxes
        .update_one(
            doc! { "_id": "aardvark-0", "status": "reviving" },
            doc! { "$set": { "status": "active" } },
        )
        .await
        .unwrap();
    assert_eq!(activated.modified_count, 1);

    let (second, end) = store
        .active_credit_owner_page(cursor.as_deref().unwrap())
        .await
        .unwrap();
    assert_eq!(second, vec![SubjectId::new("bravo")]);
    assert_eq!(end, None);

    let (again, cursor) = store.active_credit_owner_page("").await.unwrap();
    assert_eq!(
        again,
        vec![SubjectId::new("aardvark"), SubjectId::new("alpha")]
    );
    assert_eq!(cursor.as_deref(), Some("alpha"));
    client.database(&name).drop().await.unwrap();
}
