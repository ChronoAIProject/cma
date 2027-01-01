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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn credit_target_scan_advances_over_invalid_rows_and_preserves_the_exact_generation() {
    use crate::store::sandbox_mongo_integration_tests::{
        native_home_fixture::native_home, sandbox,
    };
    use layer2_core::sandbox::RuntimeBinding;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = Client::with_uri_str(uri).await.unwrap();
    let name = format!("credit_target_scan_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let payer = SubjectId::new("owner");

    // A full page with no decoded targets must still advance to the next page.
    // Seed only the query fields so the canonical read rejects these records.
    let mut rows = (0..PAGE_LIMIT)
        .map(|n| {
            let id = format!("sbx_bad_{n:03}");
            doc! { "_id": &id, "name": &id, "owner": payer.as_str(), "status": "active" }
        })
        .collect::<Vec<_>>();
    let mut active = sandbox("sbx_live");
    active.name = "live".into();
    active.runtime = Some(RuntimeBinding {
        runtime_id: "runtime-live".into(),
        runtime_version: "fixture-image".into(),
        boot_id: Some("0123456789abcdef0123456789abcdef".into()),
        provision_generation: Some(7),
        bound_at: active.created_at.clone(),
    });
    active.lifecycle.runtime_generation_high_water = 7;
    active.lifecycle.home = Some(Box::new(native_home(&active.id)));
    let active_row = crate::store::sandboxes::sandbox_document(&active, 0).unwrap();

    let mut legacy = sandbox("sbx_legacy");
    legacy.lifecycle.runtime_generation_high_water = 9;
    rows.push(crate::store::sandboxes::sandbox_document(&legacy, 0).unwrap());

    // These query envelopes must not contribute targets or move the cursor.
    rows.extend([
        doc! { "_id": "sbx_a_array", "name": "sbx_a_array", "owner": [payer.as_str()], "status": "active" },
        doc! { "_id": "sbx_a_status", "name": "sbx_a_status", "owner": payer.as_str(), "status": ["active"] },
        doc! { "_id": "sbx_a_other", "name": "sbx_a_other", "owner": "other", "status": "active" },
        doc! { "_id": "sbx_a_retired", "name": "sbx_a_retired", "owner": payer.as_str(), "status": "active",
            "retired_at": "2026-12-30T00:00:00Z" },
        doc! { "_id": "sbx_a_pausing", "name": "sbx_a_pausing", "owner": payer.as_str(), "status": "pausing" },
    ]);
    rows.push(active_row);
    store.sandboxes.insert_many(rows).await.unwrap();

    let (targets, cursor) = store.active_credit_target_page(&payer, "").await.unwrap();
    assert!(targets.is_empty());
    assert_eq!(cursor.as_deref(), Some("sbx_bad_099"));
    let (targets, cursor) = store
        .active_credit_target_page(&payer, cursor.as_deref().unwrap())
        .await
        .unwrap();
    assert_eq!(cursor, None);
    assert_eq!(
        targets,
        [CreditStopTarget {
            sandbox: active.id.clone(),
            sandbox_created_at: active.created_at.clone(),
            runtime_generation: 7,
            action: CreditStopAction::Pause,
        }]
    );
    client.database(&name).drop().await.unwrap();
}
