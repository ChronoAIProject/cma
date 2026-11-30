use super::*;

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn enabled_startup_initializes_storage_and_restart_retains_app_and_receipt() {
    let mut fixture = Fixture::new(false).await;
    fixture.allow_startup_migration().await;
    fixture.base.clear();
    fixture.base = fixture.replica().await;
    let app = fixture
        .register(
            "token-alice",
            "startup-app",
            Some("synthetic-startup-webhook-secret"),
        )
        .await;
    let webhook_url = app["webhook_url"].as_str().unwrap();
    let ping = fixture
        .webhook(
            webhook_url,
            "synthetic-startup-webhook-secret",
            "startup-ping",
            "ping",
            r#"{"zen":"Startup proof","hook_id":42,"hook":{}}"#,
        )
        .send()
        .await
        .unwrap();
    assert_eq!(ping.status(), 200);
    let receipt = ping.json::<serde_json::Value>().await.unwrap();
    for child in &mut fixture.children {
        child.kill().await.unwrap();
    }
    let restarted = fixture.replica().await;
    assert_eq!(
        fixture
            .read(
                &restarted,
                &format!("/v1/github/apps/{}", app["app_ref"].as_str().unwrap()),
                "token-alice"
            )
            .await
            .json::<serde_json::Value>()
            .await
            .unwrap(),
        app
    );
    assert_eq!(
        fixture
            .read(
                &restarted,
                &format!(
                    "/v1/github/deliveries/{}",
                    receipt["receipt_id"].as_str().unwrap()
                ),
                "token-alice"
            )
            .await
            .json::<serde_json::Value>()
            .await
            .unwrap(),
        receipt
    );
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn explicitly_disabled_flag_refuses_admission_and_preserves_integrations() {
    let mut fixture = Fixture::new(true).await;
    let app = fixture.register("token-alice", "retained-app", None).await;
    {
        let disabled = fixture.replica_with_flag(Some(false)).await;
        let capabilities = fixture
            .read(&disabled, "/v1/github/capabilities", "token-alice")
            .await
            .json::<serde_json::Value>()
            .await
            .unwrap();
        assert_eq!(capabilities["store_ready"], false);
        assert_eq!(
            fixture
                .registration(
                    &disabled,
                    "token-alice",
                    "disabled-app",
                    &json!({"app_id":43,"display_name":"Disabled"})
                )
                .send()
                .await
                .unwrap()
                .status(),
            503
        );
        assert_eq!(
            fixture
                .read(&disabled, "/v1/channels", "token-alice")
                .await
                .status(),
            200
        );
        let webhook = format!(
            "{disabled}/v1/github/apps/{}/webhooks",
            app["app_ref"].as_str().unwrap()
        );
        assert_eq!(
            fixture
                .webhook(
                    &webhook,
                    "synthetic-disabled-webhook-secret",
                    "disabled-ping",
                    "ping",
                    r#"{"hook_id":42,"hook":{}}"#
                )
                .send()
                .await
                .unwrap()
                .status(),
            503
        );
    }
    let enabled = fixture.replica().await;
    let restored = fixture
        .read(
            &enabled,
            &format!("/v1/github/apps/{}", app["app_ref"].as_str().unwrap()),
            "token-alice",
        )
        .await
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(restored, app);
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn legacy_receipt_retention_is_stamped_once_across_repeatable_upgrade() {
    use mongodb::bson::{doc, spec::BinarySubtype, Binary};
    let mut f = Fixture::new(true).await;
    let app = f
        .register(
            "token-alice",
            "legacy-receipt",
            Some("fixture-webhook-secret"),
        )
        .await;
    let body = json!({"zen":"legacy","hook_id":7,"hook":{"type":"App"}}).to_string();
    let response = f
        .webhook(
            &format!(
                "{}/v1/github/apps/{}/webhooks",
                f.base,
                app["app_ref"].as_str().unwrap()
            ),
            "fixture-webhook-secret",
            "legacy-ping",
            "ping",
            &body,
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let mut receipt: serde_json::Value = response.json().await.unwrap();
    receipt.as_object_mut().unwrap().remove("retained_until");
    let id = receipt["receipt_id"].as_str().unwrap().to_owned();
    let old=serde_json::to_vec(&json!({"id":id,"owner":"alice","kind":"delivery","value":{"receipt":receipt,"raw_body_records":[]}})).unwrap();
    let blob = cmaeg_core::seal::seal_blob(&key_ring(1), &old).unwrap();
    for child in &mut f.children {
        child.kill().await.unwrap();
    }
    let database = f.database.admin.database(&f.database.name);
    database.collection::<mongodb::bson::Document>("eg_automation_records").update_one(doc! {"_id":&id},doc! {"$set":{"blob":Binary{subtype:BinarySubtype::Generic,bytes:blob}},"$unset":{"expires_at":""}}).bypass_document_validation(true).await.unwrap();
    let markers = database.collection::<mongodb::bson::Document>("eg_schema_migrations");
    let publish_legacy_marker = || async {
        let changed = markers
            .update_one(
                doc! {"_id":"github_integrations","version":6},
                doc! {"$set":{"version":3}},
            )
            .await
            .unwrap();
        assert_eq!(
            changed.modified_count, 1,
            "each upgrade starts from a completed schema"
        );
    };
    publish_legacy_marker().await;
    f.allow_startup_migration().await;
    f.base = f.replica().await;
    let path = format!("/v1/github/deliveries/{id}");
    let migrated = f
        .read(&f.base, &path, "token-alice")
        .await
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert!(
        migrated["retained_until"].as_i64().unwrap()
            >= migrated["received_at"].as_i64().unwrap() + 7 * 86400
    );
    // Recreate a legacy startup boundary with the previous recovery worker
    // stopped, just as for the first downgrade.
    f.children.last_mut().unwrap().kill().await.unwrap();
    publish_legacy_marker().await;
    let again = f.replica().await;
    let reread = f
        .read(&again, &path, "token-alice")
        .await
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(reread, migrated);
}

/// `CMAEG_GITHUB_ENABLED` has graduated: an absent flag behaves as `true`.
#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn absent_flag_admits_like_explicitly_enabled() {
    let mut fixture = Fixture::new(true).await;
    let app = fixture.register("token-alice", "retained-app", None).await;
    let absent = fixture.replica_with_flag(None).await;
    fixture.wait_for_github(&absent).await;
    assert_eq!(
        fixture
            .registration(
                &absent,
                "token-alice",
                "absent-flag-app",
                &json!({"app_id":43,"display_name":"Absent flag"})
            )
            .send()
            .await
            .unwrap()
            .status(),
        201
    );
    let restored = fixture
        .read(
            &absent,
            &format!("/v1/github/apps/{}", app["app_ref"].as_str().unwrap()),
            "token-alice",
        )
        .await
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(restored, app);
}
