use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cached_report_reflects_live_recovery_and_regression_preserving_cursor_order() {
    let store = fixture().await;
    let at = now();
    let from = at - 3600;
    let parked_id = format!("sbx_{:032x}", 1);
    let active_id = format!("sbx_{:032x}", 2);

    seed(
        &store,
        &[
            usage_state(1, "owner-1", "Parked First", "rotating", from),
            usage_state(2, "owner-1", "Active Second", "active", from),
        ],
    )
    .await;
    insert_sandboxes(
        &store,
        &[
            updating_sandbox(
                &parked_id,
                "owner-1",
                "Parked First",
                from,
                Some(SandboxStatus::Active),
            ),
            active_sandbox(&active_id, "owner-1", "Active Second", from),
        ],
    )
    .await;

    let report = build_report(&store, from, at, &[]).await;

    // Report order for sort=status&order=asc is active_id ("active"), then parked_id ("failed").
    // Mutate BOTH live sandboxes after report generation: parked recovers -> active,
    // and the previously active Sandbox settles a failed update back to Paused.
    let recovered = active_sandbox(&parked_id, "owner-1", "Parked First", at);
    let regressed = updating_sandbox(
        &active_id,
        "owner-1",
        "Active Second",
        at,
        Some(SandboxStatus::Paused),
    );
    for sb in [&recovered, &regressed] {
        let mut row = crate::store::sandboxes::sandbox_document(sb, 2).unwrap();
        if let Some(lease) = sb.operation_lease() {
            row.insert("op_lease", mongodb::bson::serialize_to_bson(lease).unwrap());
        }
        store
            .collection("sandboxes")
            .replace_one(doc! {"_id": sb.id.as_str()}, row)
            .await
            .unwrap();
    }

    let (code, p1) = request(
        &store,
        "GET",
        &format!(
            "{BASE}/{}/sandboxes?sort=status&order=asc&limit=1",
            report.report_id
        ),
        "operator",
        true,
        Value::Null,
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(item_ids(&p1), vec![active_id.clone()]);
    assert_eq!(p1["items"][0]["status"], "paused");
    assert_eq!(
        p1["items"][0]["lifecycle"],
        json!({
            "availability": "authoritative",
            "status": "paused",
            "parked_runtime_update": true
        })
    );

    let cursor = p1["next"].as_str().unwrap();
    let encoded_cursor: String = url::form_urlencoded::byte_serialize(cursor.as_bytes()).collect();
    let (code, p2) = request(
        &store,
        "GET",
        &format!(
            "{BASE}/{}/sandboxes?sort=status&order=asc&limit=1&cursor={encoded_cursor}",
            report.report_id
        ),
        "operator",
        true,
        Value::Null,
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(item_ids(&p2), vec![parked_id.clone()]);
    assert_eq!(p2["items"][0]["status"], "active");
    assert_eq!(
        p2["items"][0]["lifecycle"],
        json!({
            "availability": "authoritative",
            "status": "active",
            "parked_runtime_update": false
        })
    );

    let (code, detail) = request(
        &store,
        "GET",
        &format!("{BASE}/{}/sandboxes/{parked_id}", report.report_id),
        "operator",
        true,
        Value::Null,
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(detail["status"], "active");
    assert_eq!(detail["lifecycle"], p2["items"][0]["lifecycle"]);

    store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn live_hydration_degrades_safely_for_missing_quarantined_owner_mismatch_and_db_errors() {
    let store = fixture().await;
    let at = now();
    let from = at - 3600;
    let id = |n: usize| format!("sbx_{n:032x}");

    // id(1): active Sandbox (healthy)
    // id(2): missing non-retired Sandbox (state says "rotating", no doc in `sandboxes`)
    // id(3): quarantined Sandbox (has `retained_sandbox_quarantine`)
    // id(4): retired Sandbox with no doc in `sandboxes` (truly absent/purged)
    // id(5): quarantined retired Sandbox (state says "retired", undecodable quarantined doc)
    let s1 = active_sandbox(&id(1), "owner-1", "Alpha Healthy", from);
    let s3 = updating_sandbox(&id(3), "owner-1", "Gamma Quarantined", from, None);

    seed(
        &store,
        &[
            usage_state(1, "owner-1", "Alpha Healthy", "active", from),
            usage_state(2, "owner-1", "Beta Missing", "rotating", from),
            usage_state(3, "owner-1", "Gamma Quarantined", "rotating", from),
            usage_state(4, "owner-1", "Delta Retired", "retired", from),
            usage_state(5, "owner-1", "Epsilon Quarantined Retired", "retired", from),
        ],
    )
    .await;
    insert_sandboxes(&store, &[s1, s3]).await;
    store
        .collection("sandboxes")
        .update_one(
            doc! {"_id": id(3)},
            doc! {"$set": {"retained_sandbox_quarantine": {"reason": "corrupt", "detected_at": ts(from)}}},
        )
        .await
        .unwrap();
    store
        .collection("sandboxes")
        .insert_one(doc! {
            "_id": id(5),
            "owner": "owner-1",
            "retained_sandbox_quarantine": {"reason": "corrupt", "detected_at": ts(from)},
        })
        .await
        .unwrap();

    // Missing and quarantined non-retired Sandboxes never match active-transition filters.
    for filter in ["rotating", "failed"] {
        let filtered = build_report(&store, from, at, &[filter]).await;
        let (_, body) = request(
            &store,
            "GET",
            &format!("{BASE}/{}/sandboxes", filtered.report_id),
            "operator",
            true,
            Value::Null,
        )
        .await;
        assert!(item_ids(&body).is_empty(), "filter={filter}: {body}");
    }

    // `statuses=["retired"]` includes truly absent retired id(4) and excludes quarantined id(5).
    let retired = build_report(&store, from, at, &["retired"]).await;
    let (code, retired_body) = request(
        &store,
        "GET",
        &format!("{BASE}/{}/sandboxes", retired.report_id),
        "operator",
        true,
        Value::Null,
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(item_ids(&retired_body), vec![id(4)]);

    let all = build_report(&store, from, at, &[]).await;
    let (code, sorted) = request(
        &store,
        "GET",
        &format!("{BASE}/{}/sandboxes?sort=status&order=asc", all.report_id),
        "operator",
        true,
        Value::Null,
    )
    .await;
    assert_eq!(code, 200);
    // "active" (1) < "retired" (4) < "unavailable" (2, 3, 5)
    assert_eq!(item_ids(&sorted), vec![id(1), id(4), id(2), id(3), id(5)]);

    let (code, initial_body) = request(
        &store,
        "POST",
        &format!("{INITIAL}/{}", all.report_id),
        "operator",
        true,
        json!({"first_page": {"limit": 50, "sort": "status", "order": "asc"}, "total_metrics": []}),
    )
    .await;
    assert_eq!(code, 200, "{initial_body}");
    let initial_rows = &initial_body["initial"]["rows"];
    assert_eq!(
        item_ids(initial_rows),
        vec![id(1), id(4), id(2), id(3), id(5)]
    );

    let expected_retired_lifecycle = json!({
        "availability": "authoritative",
        "status": "retired",
        "parked_runtime_update": false
    });
    for source in [&sorted, initial_rows] {
        let row = find_item(source, &id(4));
        assert_eq!(row["status"], "retired");
        assert_eq!(row["lifecycle"], expected_retired_lifecycle);
    }
    let (code, detail_retired) = request(
        &store,
        "GET",
        &format!("{BASE}/{}/sandboxes/{}", all.report_id, id(4)),
        "operator",
        true,
        Value::Null,
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(detail_retired["status"], "retired");
    assert_eq!(detail_retired["lifecycle"], expected_retired_lifecycle);

    for unavailable_id in [id(2), id(3), id(5)] {
        for source in [&sorted, initial_rows] {
            let row = find_item(source, &unavailable_id);
            assert_eq!(row["lifecycle"], json!({"availability": "unavailable"}));
        }
        let (code, detail) = request(
            &store,
            "GET",
            &format!("{BASE}/{}/sandboxes/{unavailable_id}", all.report_id),
            "operator",
            true,
            Value::Null,
        )
        .await;
        assert_eq!(code, 200);
        assert_eq!(detail["lifecycle"], json!({"availability": "unavailable"}));
    }

    // DB failure during live hydration must degrade to unavailable (never 503).
    let control = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap()
        .database("admin");
    control
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": "alwaysOn",
            "data": {"failCommands": ["find"], "namespace": format!("{}.sandboxes", store.db.name()), "errorCode": 50}
        })
        .await
        .unwrap();
    let page_res = store.page(&all, PageQuery::default()).await;
    let detail_res = store.detail(&all, &id(4)).await;
    control
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    let page = page_res.unwrap();
    assert_eq!(page.items.len(), 5);
    assert!(page
        .items
        .iter()
        .all(|row| row.lifecycle == Some(UsageMetricLifecycle::unavailable())));
    assert_eq!(
        detail_res.unwrap().lifecycle,
        Some(UsageMetricLifecycle::unavailable())
    );

    // Owner mismatch: HTTP route preserves 404 reauthorization refusal, while
    // direct store page/detail hydration refuses to leak the other owner's status.
    let foreign = failed_sandbox(&id(1), "owner-other", "Alpha Healthy", at);
    store
        .collection("sandboxes")
        .replace_one(
            doc! {"_id": id(1)},
            crate::store::sandboxes::sandbox_document(&foreign, 2).unwrap(),
        )
        .await
        .unwrap();
    let (code, _) = request(
        &store,
        "GET",
        &format!("{BASE}/{}/sandboxes", all.report_id),
        "operator",
        true,
        Value::Null,
    )
    .await;
    assert_eq!(code, 404);
    let hydrated_page = store.page(&all, PageQuery::default()).await.unwrap();
    let row1 = hydrated_page
        .items
        .iter()
        .find(|row| row.sandbox_id == id(1))
        .unwrap();
    assert_eq!(row1.status, "active");
    assert_eq!(row1.lifecycle, Some(UsageMetricLifecycle::unavailable()));
    let row1_detail = store.detail(&all, &id(1)).await.unwrap();
    assert_eq!(row1_detail.status, "active");
    assert_eq!(
        row1_detail.lifecycle,
        Some(UsageMetricLifecycle::unavailable())
    );

    // Even a bare ownerless quarantined doc still hydrates as unavailable rather than retired.
    store
        .collection("sandboxes")
        .update_one(doc! {"_id": id(5)}, doc! {"$unset": {"owner": ""}})
        .await
        .unwrap();
    let bare_page = store.page(&all, PageQuery::default()).await.unwrap();
    let row5 = bare_page
        .items
        .iter()
        .find(|row| row.sandbox_id == id(5))
        .unwrap();
    assert_eq!(row5.lifecycle, Some(UsageMetricLifecycle::unavailable()));
    let row5_detail = store.detail(&all, &id(5)).await.unwrap();
    assert_eq!(
        row5_detail.lifecycle,
        Some(UsageMetricLifecycle::unavailable())
    );

    store.db.drop().await.unwrap();
}
