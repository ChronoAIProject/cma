use super::*;
use crate::store::migrations::startup_schema;

mod migration_effects;
mod reporting_tests;

pub(super) const READINESS_TEST: &str =
    "startup::recovery::tests::mongo::readyz_50k_reaches_200_while_reconciliation_is_held";

pub(super) async fn provision(
    db: &Database,
    uri: &str,
    operator: &str,
    empty: bool,
    predecessor: bool,
) -> (Database, url::Url) {
    let binary = std::env::var_os("CMA_E1_PRODUCTION_BIN");
    let role = match &binary {
        Some(binary) => {
            let mut command = command(binary, db, None, empty);
            run(command.args(["--print-migration-role", startup_schema::ID])).await
        }
        None => startup_schema::fixture_role(db).await.unwrap(),
    };
    let mut schema_uri = fixture_user(db, uri, "fixture_schema_migrator", role).await;
    schema_uri
        .query_pairs_mut()
        .append_pair("appName", "fixture-routing-migrator");
    let mut options = ClientOptions::parse(schema_uri.as_str()).await.unwrap();
    crate::store::transaction_barrier::bind(&mut options, db.name());
    let schema_db = Client::with_options(options).unwrap().database(db.name());
    if predecessor {
        let outcome = Box::pin(startup_schema::apply_fixture(&schema_db, empty, true))
            .await
            .unwrap();
        assert_eq!(outcome["outcome"], "completed");
        return (schema_db, schema_uri);
    }
    match binary {
        Some(binary) => {
            let mut cli = command(&binary, db, Some(schema_uri.as_str()), empty);
            let plan: serde_json::Value =
                run(cli.args(["--migration-plan", startup_schema::ID])).await;
            let checksum = plan["checksum"].as_str().unwrap();
            let image = format!(
                "ghcr.io/fixture/cma-agent-manager@sha256:{}",
                "a".repeat(64)
            );
            if empty {
                verify_definite_failure(&binary, db, schema_uri.as_str(), checksum, &image).await;
            }
            let mut cli = command(&binary, db, Some(schema_uri.as_str()), empty);
            let outcome: serde_json::Value =
                run(cli.args(["--migration-apply", startup_schema::ID, checksum, &image])).await;
            assert_eq!(outcome["outcome"], "completed");
            let mut cli = command(&binary, db, Some(schema_uri.as_str()), empty);
            let status: serde_json::Value =
                run(cli.args(["--migration-status", startup_schema::ID])).await;
            assert_eq!(status["completed"], true);
            assert_eq!(status["deployment_prepared"], true);
            if empty {
                verify_uncertain_followup(
                    &binary,
                    db,
                    schema_uri.as_str(),
                    operator,
                    checksum,
                    &image,
                )
                .await;
                verify_coverage_date_retry(&binary, db, schema_uri.as_str(), checksum, &image)
                    .await;
            }
            let expected_visitors = if empty { 1 } else { 2 };
            assert_eq!(db.collection::<Document>("platform_settings").count_documents(doc! {
                "_id":"platform", "settings.limits.visitor_max_sandboxes": expected_visitors,
            }).await.unwrap(), 1);
            assert!(db
                .collection::<Document>("sandbox_admissions")
                .find_one(doc! {"_id":{"scope":"registration_capacity"}})
                .await
                .unwrap()
                .is_some());
            if empty {
                let output = command(&binary, db, Some(schema_uri.as_str()), empty)
                    .env("CHRONO_SANDBOX_CPU", "2")
                    .args(["--migration-apply", startup_schema::ID, checksum, &image])
                    .output()
                    .await
                    .unwrap();
                assert!(!output.status.success());
                assert!(String::from_utf8_lossy(&output.stderr)
                    .contains("existing default profiles do not match deployment configuration"));
                let status: serde_json::Value =
                    run(command(&binary, db, Some(schema_uri.as_str()), empty)
                        .env("CHRONO_SANDBOX_CPU", "2")
                        .args(["--migration-status", startup_schema::ID]))
                    .await;
                assert_eq!(status["deployment_prepared"], false);
                assert_eq!(
                    status["deployment_error"],
                    "existing default profiles do not match deployment configuration"
                );
            }
        }
        None => Box::pin(startup_schema::provision_fixture(&schema_db, empty))
            .await
            .unwrap(),
    }
    (schema_db, schema_uri)
}

async fn verify_definite_failure(
    binary: &std::ffi::OsStr,
    db: &Database,
    writer: &str,
    checksum: &str,
    image: &str,
) {
    let admin = db.client().database("admin");
    admin.run_command(doc! {
        "configureFailPoint":"failCommand", "mode":{"times":1},
        "data":{
            "failCommands":["update"], "namespace":format!("{}.runtime_backend_routes", db.name()),
            "appName":"fixture-routing-migrator", "errorCode":2,
        },
    }).await.unwrap();
    let outcome = command(binary, db, Some(writer), true)
        .args(["--migration-apply", startup_schema::ID, checksum, image])
        .output()
        .await
        .unwrap();
    assert!(!outcome.status.success());
    assert!(
        String::from_utf8_lossy(&outcome.stderr).contains("startup migration prerequisite failed")
    );
    let status: serde_json::Value =
        run(command(binary, db, Some(writer), true)
            .args(["--migration-status", startup_schema::ID]))
        .await;
    assert_eq!(status["completed"], false);
    assert_eq!(status["deployment_prepared"], false);
    assert!(status["pending_effect"].is_null());
    assert_eq!(status["latest_attempt"]["outcome"], "failed");
}

async fn verify_uncertain_followup(
    binary: &std::ffi::OsStr,
    db: &Database,
    writer: &str,
    operator: &str,
    checksum: &str,
    image: &str,
) {
    let completion = doc! {"_id":format!("completed:{}", startup_schema::ID)};
    let history = db.collection::<Document>(atomic_lifecycle::LEDGER);
    let original = history.find_one(completion.clone()).await.unwrap().unwrap();
    let routes = db.collection::<Document>("runtime_backend_routes");
    let id = doc! {"_id":"provider-routing-initialized:fixture"};
    let marker = routes
        .find_one_and_delete(id.clone())
        .await
        .unwrap()
        .unwrap();
    db.client().database("admin").run_command(doc! {
        "configureFailPoint":"failCommand", "mode":{"times":2},
        "data":{
            "failCommands":["update"], "namespace":format!("{}.runtime_backend_routes", db.name()),
            "appName":"fixture-routing-migrator", "closeConnection":true,
        },
    }).await.unwrap();
    let attempt = || {
        let mut cli = command(binary, db, Some(writer), true);
        cli.args(["--migration-apply", startup_schema::ID, checksum, image]);
        cli
    };
    assert!(!attempt().output().await.unwrap().status.success());
    // Model a previously dispatched write becoming visible after its client exits.
    routes.insert_one(marker.clone()).await.unwrap();
    assert!(!attempt().output().await.unwrap().status.success());
    let status: serde_json::Value =
        run(command(binary, db, Some(writer), true)
            .args(["--migration-status", startup_schema::ID]))
        .await;
    assert_eq!(status["completed"], true);
    assert_eq!(status["deployment_prepared"], false);
    let pending = &status["pending_effect"];
    assert_eq!(pending["pending_label"], "prepareRuntimeRouting");
    assert_eq!(
        pending["pending_command"]["prepareRuntimeRouting"]["filter"]["_id"],
        "provider-routing-initialized:fixture"
    );
    let fence = pending["fence"].as_i64().unwrap().to_string();
    let result: serde_json::Value = run(command(binary, db, Some(operator), true).args([
        "--migration-reconcile",
        startup_schema::ID,
        pending["holder"].as_str().unwrap(),
        &fence,
        pending["pending_checksum"].as_str().unwrap(),
        "Disposable fixture drained the failed migration process and observed the marker",
    ]))
    .await;
    assert_eq!(result["outcome"], "reconciled");
    let result: serde_json::Value = run(&mut attempt()).await;
    assert_eq!(result["outcome"], "prepared");
    let status: serde_json::Value =
        run(command(binary, db, Some(writer), true)
            .args(["--migration-status", startup_schema::ID]))
        .await;
    assert_eq!(status["deployment_prepared"], true);
    assert_eq!(status["latest_attempt"]["outcome"], "completed");
    assert!(status["pending_effect"].is_null());
    assert_eq!(history.find_one(completion).await.unwrap(), Some(original));
    assert_eq!(routes.find_one(id).await.unwrap(), Some(marker));
}

async fn verify_coverage_date_retry(
    binary: &std::ffi::OsStr,
    db: &Database,
    writer: &str,
    checksum: &str,
    image: &str,
) {
    let clock = db.run_command(doc! {"hello":1}).await.unwrap();
    let today = clock
        .get_datetime("localTime")
        .unwrap()
        .timestamp_millis()
        .div_euclid(86_400_000);
    let attempt = |first_day: i64| {
        let mut cli = command(binary, db, Some(writer), true);
        cli.env("CHRONO_SANDBOX_CREATION_OUTCOME_LOOKUP_ENABLED", "true")
            .env("CHRONO_SANDBOX_CREATION_OUTCOME_DEPLOYMENT", "d".repeat(64))
            .env("CHRONO_SANDBOX_CREATION_OUTCOME_EPOCH", "e".repeat(32))
            .env(
                "CHRONO_SANDBOX_CREATION_OUTCOME_FIRST_UTC_DAY",
                first_day.to_string(),
            )
            .args(["--migration-apply", startup_schema::ID, checksum, image]);
        cli
    };
    assert!(!attempt(today).output().await.unwrap().status.success());
    let status: serde_json::Value =
        run(command(binary, db, Some(writer), true)
            .args(["--migration-status", startup_schema::ID]))
        .await;
    assert!(status["pending_effect"].is_null());
    assert_eq!(status["latest_attempt"]["outcome"], "failed");
    let outcome: serde_json::Value = run(&mut attempt(today + 1)).await;
    assert_eq!(outcome["outcome"], "prepared");
}

fn command(
    binary: &std::ffi::OsStr,
    db: &Database,
    uri: Option<&str>,
    native: bool,
) -> tokio::process::Command {
    let mut cli = tokio::process::Command::new(binary);
    cli.env_clear()
        .env("CHRONO_MONGODB_DATABASE", db.name())
        .env("CHRONO_DEPLOYMENT_ID", "fixture")
        .env("CHRONO_WARM_POOL_V2_ENABLED", "true")
        .env("CHRONO_FEATURE_SWITCHES",
            "CHRONO_ADMISSION_CEILINGS_WRITES_ENABLED=true,CHRONO_VISITOR_TWO_SANDBOX_DEFAULTS_ENABLED=true");
    if native {
        cli.env("CHRONO_VISITOR_TWO_SANDBOX_DEFAULTS_ENABLED", "false");
    }
    if let Some(uri) = uri {
        cli.env("CHRONO_MONGODB_URI", uri);
    }
    if native {
        cli.env("CHRONO_SANDBOX_PROVIDER", "agent-sandbox");
    }
    cli
}

async fn migration_opcounters(db: &Database) -> Document {
    db.client()
        .database("admin")
        .run_command(doc! {"serverStatus": 1})
        .await
        .unwrap()
        .get_document("opcounters")
        .unwrap()
        .clone()
}

async fn run<T: serde::de::DeserializeOwned>(command: &mut tokio::process::Command) -> T {
    let output = command.output().await.unwrap();
    assert!(
        output.status.success(),
        "startup schema command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

impl Fixture {
    pub(in crate::startup::recovery) fn launch_readiness_sample(
        &self,
        bind: &str,
        inventory: &str,
        authority: &str,
    ) -> tokio::process::Child {
        let Some(binary) = std::env::var_os("CMA_E1_PRODUCTION_BIN") else {
            return self.launch(bind, inventory, authority);
        };
        self.configured_command(binary, bind, inventory, authority)
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap()
    }
}

impl Fixture {
    pub(in crate::startup::recovery) async fn assert_cli_refuses_mismatched_receipt(&self) {
        let Some(binary) = std::env::var_os("CMA_E1_PRODUCTION_BIN") else {
            return;
        };
        let uri = self.migration_uri.as_str();
        let schema = startup_schema::ID;
        let checksum = startup_schema::fixture_checksum(&self.db).await.unwrap();
        let image = format!(
            "ghcr.io/fixture/cma-agent-manager@sha256:{}",
            "a".repeat(64)
        );
        for args in [
            vec!["--migration-status", schema],
            vec!["--migration-apply", schema, &checksum, &image],
        ] {
            let output = command(&binary, &self.db, Some(uri), true)
                .args(args)
                .output()
                .await
                .unwrap();
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr)
                .contains("migration completion receipt missing or invalid"));
        }
    }

    pub(in crate::startup::recovery) async fn seed_migrated_runtime_routes(
        &self,
        sandbox_count: u32,
    ) {
        use crate::store::runtime_routing::MongoRuntimeRouting;
        let ledger = self.db.collection::<Document>(atomic_lifecycle::LEDGER);
        let completion = doc! {"_id":format!("completed:{}", startup_schema::ID)};
        let original = ledger.find_one(completion.clone()).await.unwrap().unwrap();
        let migration_witness = if let Some(binary) = std::env::var_os("CMA_E1_PRODUCTION_BIN") {
            let Some(expected_source) = option_env!("CHRONO_BUILD_SHA") else {
                panic!("production migration receipts require a stamped CMA test binary");
            };
            let uri = self.migration_uri.as_str();
            let plan: serde_json::Value = run(command(&binary, &self.db, Some(uri), true)
                .args(["--migration-plan", startup_schema::ID]))
            .await;
            assert_eq!(plan["postcondition_ready"], false);
            let image = format!(
                "ghcr.io/fixture/cma-agent-manager@sha256:{}",
                "a".repeat(64)
            );
            let attempt = command(&binary, &self.db, Some(uri), true)
                .args([
                    "--migration-apply",
                    startup_schema::ID,
                    plan["checksum"].as_str().unwrap(),
                    &image,
                ])
                .output()
                .await
                .unwrap();
            assert!(!attempt.status.success());
            let rejected: serde_json::Value = run(command(&binary, &self.db, Some(uri), true)
                .args(["--migration-status", startup_schema::ID]))
            .await;
            assert!(rejected["pending_effect"].is_null());
            assert_eq!(rejected["latest_attempt"]["outcome"], "failed");
            MongoRuntimeRouting::prepare_predecessor_routes(&self.db, "fixture")
                .await
                .unwrap();
            let route_count = self
                .db
                .collection::<Document>("runtime_backend_routes")
                .count_documents(doc! {"backend": "opensandbox"})
                .await
                .unwrap();
            assert_eq!(route_count, u64::from(sandbox_count));
            let before = migration_opcounters(&self.db).await;
            let migration_started = Instant::now();
            let result: serde_json::Value =
                run(command(&binary, &self.db, Some(uri), true).args([
                    "--migration-apply",
                    startup_schema::ID,
                    plan["checksum"].as_str().unwrap(),
                    &image,
                ]))
                .await;
            let elapsed_us = migration_started.elapsed().as_micros();
            let after = migration_opcounters(&self.db).await;
            println!(
                "readyz_native_migration_counters {}",
                serde_json::json!({
                    "elapsed_us": elapsed_us,
                    "predecessor_routes": route_count,
                    "before": before,
                    "after": after,
                }),
            );
            assert_eq!(result["outcome"], "prepared");
            let status: serde_json::Value = run(command(&binary, &self.db, Some(uri), true)
                .args(["--migration-status", startup_schema::ID]))
            .await;
            assert_eq!(status["deployment_prepared"], true);
            assert_eq!(status["latest_attempt"]["outcome"], "completed");
            assert!(status["pending_effect"].is_null());
            assert_eq!(status["completed"], true);
            assert_eq!(status["latest_attempt"]["source"], expected_source);
            assert_eq!(status["latest_attempt"]["image"], image);
            let checksum = plan["checksum"].as_str().unwrap();
            assert_eq!(status["checksum"], checksum);
            Some((checksum.to_owned(), expected_source))
        } else {
            MongoRuntimeRouting::prepare_predecessor_routes(&self.db, "fixture")
                .await
                .unwrap();
            Box::pin(startup_schema::provision_fixture(&self.migration_db, true))
                .await
                .unwrap();
            None
        };
        assert_eq!(ledger.find_one(completion).await.unwrap(), Some(original));
        let routes = self.db.collection::<Document>("runtime_backend_routes");
        let marker = doc! {"_id": "provider-routing-initialized:fixture"};
        assert!(routes.find_one(marker).await.unwrap().is_some());
        assert_eq!(
            routes
                .count_documents(doc! {"backend": "opensandbox"})
                .await
                .unwrap(),
            u64::from(sandbox_count)
        );
        if let Some((checksum, source)) = migration_witness {
            println!(
                "readyz_production_migration_applied migration={} checksum={checksum} source={source} routes={sandbox_count}",
                startup_schema::ID,
            );
        }
    }
}
