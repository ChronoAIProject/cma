use super::*;
use crate::store::migrations::startup_schema;

pub(super) const READINESS_TEST: &str =
    "startup::recovery::tests::mongo::readyz_50k_reaches_200_while_reconciliation_is_held";

pub(super) async fn provision(db: &Database, uri: &str, operator: &str, empty: bool) -> Database {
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
                interrupt_and_reconcile(
                    &binary,
                    db,
                    schema_uri.as_str(),
                    operator,
                    checksum,
                    &image,
                )
                .await;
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
            }
        }
        None => Box::pin(startup_schema::provision_fixture(&schema_db, empty))
            .await
            .unwrap(),
    }
    schema_db
}

async fn interrupt_and_reconcile(
    binary: &std::ffi::OsStr,
    db: &Database,
    writer: &str,
    operator: &str,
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
    let pending = &status["pending_effect"];
    assert_eq!(pending["pending_label"], "prepareRuntimeRouting");
    let fence = pending["fence"].as_i64().unwrap().to_string();
    let result: serde_json::Value = run(command(binary, db, Some(operator), true).args([
        "--migration-reconcile",
        startup_schema::ID,
        pending["holder"].as_str().unwrap(),
        &fence,
        pending["pending_checksum"].as_str().unwrap(),
        "Disposable fixture migration process exited after a definite server refusal",
    ]))
    .await;
    assert_eq!(result["outcome"], "reconciled");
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
