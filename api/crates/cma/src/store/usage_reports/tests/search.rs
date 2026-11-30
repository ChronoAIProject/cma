use super::{allocated::request, *};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn personal_usage_matches_generated_sandbox_name_suffixes() {
    let store = fixture().await;
    let from = (now() - 3600) / 60 * 60;
    let mut own = state(1, from);
    own.name = "New task sandbox fedcba9876543210fedcba9876543210".into();
    let mut foreign = state(2, from);
    foreign.name = own.name.clone();
    let mut ordinary = state(13, from);
    ordinary.name = "Research sandbox fedcba-not-an-id".into();
    seed(&store, &[own.clone(), foreign, ordinary]).await;

    let path = "/api/v1/usage/metrics/reports";
    for (search, expected) in [
        ("New task sandbox fedcba9876543210fedcba9876543210", true),
        ("fedcba9", true),
        ("  FEDCBA9876543210FEDCBA9876543210 ", true),
        ("sbx_fedcba9", true),
        (own.sandbox_id.as_str(), true),
        ("fedcba-not-an-id", false),
        ("9876543210", false),
        ("task sandbox", false),
    ] {
        let (status, pending) = request(
            &store,
            "POST",
            path,
            "owner-1",
            false,
            serde_json::json!({"from":from,"to":from+60,"filters":{"search":search}}),
        )
        .await;
        assert_eq!(status, 202, "{search}: {pending}");
        let id = pending["report_id"].as_str().unwrap();
        let lease = store
            .claim_report("report:0", "name-suffix-search")
            .await
            .unwrap()
            .unwrap();
        let generated =
            crate::sandbox_metrics::generate_fixture_with_collection(store.clone(), &lease, false)
                .await
                .unwrap();
        store.finish_report(&lease, generated, true).await.unwrap();
        let (status, rows) = request(
            &store,
            "GET",
            &format!("{path}/{id}/sandboxes"),
            "owner-1",
            false,
            serde_json::Value::Null,
        )
        .await;
        assert_eq!(status, 200, "{search}: {rows}");
        let items = rows["items"].as_array().unwrap();
        assert_eq!(items.len(), usize::from(expected), "{search}");
        if expected {
            assert_eq!(items[0]["sandbox_id"], own.sandbox_id.as_str(), "{search}");
        }
    }
    store.db.drop().await.unwrap();
}
