use super::*;

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn missing_base_migration_authority_keeps_github_unavailable_but_http_healthy() {
    use mongodb::bson::doc;
    let mut fixture = Fixture::new(true).await;
    let database = fixture.database.admin.database(&fixture.database.name);
    database
        .collection::<mongodb::bson::Document>("eg_schema_migrations")
        .delete_one(doc! {"_id":"github_channel_guard"})
        .await
        .unwrap();
    for child in &mut fixture.children {
        child.kill().await.unwrap();
    }
    let base = fixture.spawn_replica().await;
    let channels = fixture.read(&base, "/v1/channels", "token-alice").await;
    assert_eq!(channels.status(), 200);
    let capabilities = fixture
        .read(&base, "/v1/github/capabilities", "token-alice")
        .await
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(capabilities["store_ready"], false);
}

async fn legacy_channel_validator_fixture() -> (Fixture, mongodb::Database) {
    use mongodb::bson::doc;
    let mut fixture = Fixture::new(true).await;
    fixture.allow_startup_migration().await;
    for child in &mut fixture.children {
        child.kill().await.unwrap();
    }
    let database = fixture.database.admin.database(&fixture.database.name);
    database
        .collection::<mongodb::bson::Document>("eg_schema_migrations")
        .delete_one(doc! {"_id":"github_channel_guard"})
        .await
        .unwrap();
    let old_validator = doc! {
        "$jsonSchema": {
            "bsonType":"object",
            "additionalProperties":false,
            "required":["_id","owner","blob","version","schema_version"],
            "properties": {
                "_id":{"bsonType":"string"},
                "owner":{"bsonType":"string","minLength":1,"maxLength":512},
                "blob":{"bsonType":"binData"},
                "version":{"bsonType":"long","minimum":1},
                "schema_version":{"enum":[1]}
            }
        }
    };
    database
        .run_command(doc! {
            "collMod":"eg_channel_records",
            "validator":old_validator,
            "validationLevel":"strict",
            "validationAction":"error"
        })
        .await
        .unwrap();
    (fixture, database)
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn old_channel_validator_is_upgraded_before_github_admission_without_manual_migrate() {
    use futures_util::TryStreamExt;
    use mongodb::bson::doc;

    let (mut fixture, database) = legacy_channel_validator_fixture().await;
    fixture.base = fixture.replica().await;
    let marker = database
        .collection::<mongodb::bson::Document>("eg_schema_migrations")
        .find_one(doc! {"_id":"github_channel_guard","version":1})
        .await
        .unwrap();
    assert!(
        marker.is_some(),
        "startup must install the additive guard marker"
    );
    let collections = database
        .list_collections()
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    let validator = collections
        .into_iter()
        .find(|info| info.name == "eg_channel_records")
        .and_then(|info| info.options.validator);
    assert!(validator
        .as_ref()
        .is_some_and(|validator| validator.to_string().contains("guard_revision")));
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn startup_migration_does_not_hold_the_serving_connection_pool() {
    use mongodb::bson::doc;

    let (mut fixture, database) = legacy_channel_validator_fixture().await;
    let application = format!("github-startup-pool-{}", uuid::Uuid::new_v4());
    fixture
        .database
        .uri
        .push_str(&format!("&maxPoolSize=1&appName={application}"));
    let admin = fixture.database.admin.database("admin");
    let armed = admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1},
            "data": {
                "appName": &application, "failCommands": ["collMod"],
                // Longer than the membership lease.
                "blockConnection": true, "blockTimeMS": 18000
            }
        })
        .await
        .unwrap();
    let base = fixture.spawn_replica().await;
    admin
        .run_command(doc! {
            "waitForFailPoint": "failCommand",
            "timesEntered": armed.get_i64("count").or_else(|_| armed.get_i32("count").map(i64::from)).unwrap() + 1,
            "maxTimeMS": 5000,
        })
        .await
        .unwrap();
    let channels = fixture.read(&base, "/v1/channels", "token-alice").await;
    assert_eq!(channels.status(), 200);
    let gateway = fixture.children.last_mut().unwrap();
    readiness::wait_for_github(&fixture.client, gateway).await;
    assert!(database
        .collection::<mongodb::bson::Document>("eg_schema_migrations")
        .find_one(doc! {"_id":"github_channel_guard","version":1})
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn blocked_github_initialization_keeps_http_available_and_recovers_without_restart() {
    use mongodb::bson::doc;
    use std::time::Duration;
    let mut fixture = Fixture::new(true).await;
    fixture.allow_startup_migration().await;
    let database = fixture.database.admin.database(&fixture.database.name);
    database
        .collection::<mongodb::bson::Document>("eg_schema_migrations")
        .update_one(
            doc! {"_id":"github_integrations"},
            doc! {"$set":{"version":1}},
        )
        .write_concern(
            mongodb::options::WriteConcern::builder()
                .w(mongodb::options::Acknowledgment::Majority)
                .build(),
        )
        .await
        .unwrap();
    let mut session = fixture.database.admin.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    database
        .collection::<mongodb::bson::Document>("eg_schema_migrations")
        .update_one(
            doc! {"_id":"github_integrations"},
            doc! {"$set":{"version":2}},
        )
        .session(&mut session)
        .await
        .unwrap();
    let started = tokio::time::timeout(Duration::from_secs(3), fixture.spawn_replica()).await;
    let observed = if let Ok(base) = &started {
        let channels = fixture
            .read(base, "/v1/channels", "token-alice")
            .await
            .status();
        let capabilities = fixture
            .read(base, "/v1/github/capabilities", "token-alice")
            .await
            .json::<serde_json::Value>()
            .await
            .unwrap();
        Some((channels, capabilities))
    } else {
        None
    };
    session.abort_transaction().await.unwrap();
    let base = started.expect("GitHub initialization must not delay HTTP startup");
    let (channels, capabilities) = observed.unwrap();
    assert_eq!(channels, 200);
    assert_eq!(capabilities["store_ready"], false);
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let capabilities = fixture
                .read(&base, "/v1/github/capabilities", "token-alice")
                .await
                .json::<serde_json::Value>()
                .await
                .unwrap();
            if capabilities["store_ready"] == true {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("GitHub becomes available after the database resumes");
    let response = fixture
        .registration(
            &base,
            "token-alice",
            "after-delayed-init",
            &json!({"app_id":42,"display_name":"Recovered without restart"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn unknown_future_schema_is_not_activated_or_downgraded_by_startup() {
    use mongodb::bson::doc;
    let mut fixture = Fixture::new(true).await;
    let app = fixture.register("token-alice", "future-reader", None).await;
    fixture.allow_startup_migration().await;
    let markers = fixture
        .database
        .admin
        .database(&fixture.database.name)
        .collection::<mongodb::bson::Document>("eg_schema_migrations");
    markers
        .update_one(
            doc! {"_id":"github_integrations"},
            doc! {"$set":{"version":99}},
        )
        .bypass_document_validation(true)
        .await
        .unwrap();
    for _attempt in 0..2 {
        let incompatible = fixture.spawn_replica().await;
        let capabilities = fixture
            .read(&incompatible, "/v1/github/capabilities", "token-alice")
            .await
            .json::<serde_json::Value>()
            .await
            .unwrap();
        assert_eq!(capabilities["store_ready"], false);
        assert_eq!(
            fixture
                .read(&incompatible, "/v1/channels", "token-alice")
                .await
                .status(),
            200
        );
    }
    markers
        .update_one(
            doc! {"_id":"github_integrations"},
            doc! {"$set":{"version":2}},
        )
        .await
        .unwrap();
    let compatible = fixture.replica().await;
    assert_eq!(
        fixture
            .read(
                &compatible,
                &format!("/v1/github/apps/{}", app["app_ref"].as_str().unwrap()),
                "token-alice"
            )
            .await
            .json::<serde_json::Value>()
            .await
            .unwrap(),
        app
    );
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn incomplete_upgrade_stays_unavailable_and_resumes_after_the_external_fault_is_fixed() {
    use mongodb::{bson::doc, options::IndexOptions, IndexModel};
    let mut fixture = Fixture::new(true).await;
    let app = fixture
        .register("token-alice", "before-interruption", None)
        .await;
    fixture.allow_startup_migration().await;
    let database = fixture.database.admin.database(&fixture.database.name);
    database
        .collection::<mongodb::bson::Document>("eg_schema_migrations")
        .update_one(
            doc! {"_id":"github_integrations"},
            doc! {"$set":{"version":1}},
        )
        .await
        .unwrap();
    let records = database.collection::<mongodb::bson::Document>("eg_automation_records");
    records.drop_index("owner_1_kind_1__id_1").await.unwrap();
    records
        .create_index(
            IndexModel::builder()
                .keys(doc! {"owner":1,"kind":1,"_id":1})
                .options(IndexOptions::builder().unique(true).build())
                .build(),
        )
        .await
        .unwrap();
    let interrupted = fixture.spawn_replica().await;
    let capabilities = fixture
        .read(&interrupted, "/v1/github/capabilities", "token-alice")
        .await
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(capabilities["store_ready"], false);
    assert_eq!(
        fixture
            .registration(
                &interrupted,
                "token-alice",
                "during-interruption",
                &json!({"app_id":43,"display_name":"Unavailable"})
            )
            .send()
            .await
            .unwrap()
            .status(),
        503
    );
    assert_eq!(
        fixture
            .read(&interrupted, "/v1/channels", "token-alice")
            .await
            .status(),
        200
    );
    records.drop_index("owner_1_kind_1__id_1").await.unwrap();
    let recovered = fixture.replica().await;
    assert_eq!(
        fixture
            .read(
                &recovered,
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
            .registration(
                &recovered,
                "token-alice",
                "after-interruption",
                &json!({"app_id":43,"display_name":"Recovered"})
            )
            .send()
            .await
            .unwrap()
            .status(),
        201
    );
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn concurrent_startups_converge_on_one_usable_integration_store() {
    let mut fixture = Fixture::new(false).await;
    fixture.allow_startup_migration().await;
    let database = fixture.database.admin.database(&fixture.database.name);
    database
        .collection::<mongodb::bson::Document>("eg_schema_migrations")
        .delete_one(mongodb::bson::doc! {"_id":"github_channel_guard"})
        .await
        .unwrap();
    let ledger = database.collection::<mongodb::bson::Document>(cmaeg::migrations::LEDGER);
    let baseline_fence = ledger
        .find_one(mongodb::bson::doc! {"_id":"runner"})
        .await
        .unwrap()
        .unwrap()
        .get_i64("fence")
        .unwrap();
    let mut startups = Vec::new();
    for number in 0..2 {
        let mut command = fixture.files.command(
            "127.0.0.1:0",
            &fixture.cma,
            &fixture.nyxid,
            &fixture.provider,
        );
        fixture.database.configure_gateway(&mut command);
        command
            .env("CMAEG_MONGODB_AUTHORITY_MODE", "shared-schema")
            .env("CMAEG_PUBLIC_URL", &fixture.public_origin)
            .env("CMAEG_PUBLIC_API_URL", &fixture.base)
            .env("CMAEG_CMA_BASE_URL", fixture.provider.base_url())
            .env_remove("CMAEG_REPLICA_ADDRESS");
        let log = fixture.files.dir.join(format!("parallel-{number}.log"));
        startups.push(async move { EphemeralGateway::start(command, &log).await });
    }
    let mut bases = Vec::new();
    for mut gateway in futures_util::future::join_all(startups).await {
        readiness::wait_for_github(&fixture.client, &mut gateway).await;
        bases.push(gateway.base.clone());
        fixture.children.push(gateway);
    }
    for migration in ["gateway-base-v2", "gateway-automation-v6"] {
        assert_eq!(ledger.count_documents(mongodb::bson::doc!{"kind":"attempt","migration":migration,"outcome":"completed","fence":{"$gt":baseline_fence},"effects":{"$gt":0}}).await.unwrap(),1);
    }
    let body = json!({"app_id":42,"display_name":"Concurrent startup"});
    let created = fixture
        .registration(&bases[0], "token-alice", "parallel-app", &body)
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
    let replayed = fixture
        .registration(&bases[1], "token-alice", "parallel-app", &body)
        .send()
        .await
        .unwrap();
    assert_eq!(replayed.status(), 200);
    assert_eq!(
        created.json::<serde_json::Value>().await.unwrap(),
        replayed.json::<serde_json::Value>().await.unwrap()
    );
}

#[path = "startup_restart.rs"]
mod restart;
