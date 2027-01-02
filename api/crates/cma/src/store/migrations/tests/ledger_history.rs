//! Lifecycle status reads every migration back from the authoritative ledger.
use super::*;

const SHIPPED_WAVE_ONE_CHECKSUM: &str =
    "103140978fcffd13c96fd0dfe6ae1192573d7c9d921e1668cb8d54af27cd2095";
/// Set in a child test process that runs one status through the CLI dispatch.
const CLI_CHILD: &str = "CMA_TEST_LEDGER_HISTORY_CLI";
const CLI_LINE: &str = "CMA_LEDGER_HISTORY_CLI_V1 ";

fn arguments(values: &[&str]) -> Vec<String> {
    values.iter().map(ToString::to_string).collect()
}

fn release() -> Release<'static> {
    Release {
        source: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        image: "example.invalid/cma-agent-manager@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    }
}

/// A user holding only `role`, connected, and its connection string.
pub(crate) async fn ledger_user(
    database: &mongodb::Database,
    user: &str,
    role: Document,
) -> (mongodb::Database, url::Url) {
    let role_name = role.get_str("createRole").unwrap().to_owned();
    database.run_command(role).await.unwrap();
    let password = uuid::Uuid::new_v4().simple().to_string();
    database
        .run_command(doc! {"createUser": user, "pwd": &password, "roles": [role_name]})
        .await
        .unwrap();
    let mut uri = url::Url::parse(&std::env::var("CHRONO_TEST_MONGODB_URI").unwrap()).unwrap();
    uri.set_username(user).unwrap();
    uri.set_password(Some(&password)).unwrap();
    let connection: Vec<_> = uri
        .query_pairs()
        .into_owned()
        .filter(|(key, _)| !key.eq_ignore_ascii_case("authSource"))
        .collect();
    uri.query_pairs_mut()
        .clear()
        .extend_pairs(connection)
        .append_pair("authSource", database.name());
    let options = ClientOptions::parse(uri.as_str()).await.unwrap();
    let client = Client::with_options(options).unwrap();
    (client.database(database.name()), uri)
}

/// `cma --migration-status <id>` through the normal command dispatch and its
/// authority check, in a child process given only the migration environment.
async fn cli_status(uri: &url::Url, database: &str, id: &str) -> serde_json::Value {
    let module = module_path!().split_once("::").unwrap().1;
    let test = format!("{module}::status_reads_back_historical_and_successor_ledger_receipts");
    let output = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &test, "--ignored", "--nocapture"])
        .env(CLI_CHILD, id)
        .env("CHRONO_MONGODB_URI", uri.as_str())
        .env("CHRONO_MONGODB_DATABASE", database)
        .env("CHRONO_MONGODB_AUTHORITY_MODE", "isolated")
        .output()
        .await
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{stdout}");
    let line = stdout
        .lines()
        .find_map(|line| line.strip_prefix(CLI_LINE))
        .expect("the child prints one CLI status");
    serde_json::from_str(line).unwrap()
}

#[test]
fn historical_wave_one_routes_only_to_status() {
    let id = lifecycle_history::WAVE_ONE_ID;
    let status = arguments(&["--migration-status", id]);
    assert!(is_command(&status));
    assert_eq!(
        LifecycleCommand::parse(&status),
        Ok(LifecycleCommand::Status(id))
    );
    for refused in [
        arguments(&["--migration-plan", id]),
        arguments(&["--migration-apply", id, "checksum", "image"]),
        arguments(&["--migration-activate", id, "evidence"]),
        arguments(&[
            "--migration-reconcile",
            id,
            "attempt",
            "7",
            "effect",
            "evidence",
        ]),
        arguments(&["--print-migration-role", id]),
    ] {
        assert!(LifecycleCommand::parse(&refused).is_err(), "{refused:?}");
    }
}

#[tokio::test]
#[ignore = "requires disposable replica-set MongoDB"]
async fn status_reads_back_historical_and_successor_ledger_receipts() {
    if let Ok(id) = std::env::var(CLI_CHILD) {
        let status = command(&arguments(&["--migration-status", &id]))
            .await
            .unwrap_or_else(|reason| serde_json::json!({ "refused": reason }));
        println!("{CLI_LINE}{status}");
        return;
    }
    let (_, database, _) = fixture().await;
    let name = database.name().to_owned();
    let operator_role = cma_service_migrations::operator_role(&name, atomic_lifecycle::LEDGER);
    let (operator, _) = ledger_user(&database, "history-operator", operator_role).await;
    atomic_lifecycle::runner(&operator)
        .await
        .unwrap()
        .activate("Drained fixture writers")
        .await
        .unwrap();
    let migrator_role = atomic_lifecycle::role(&name, true);
    let (migrator, migrator_uri) = ledger_user(&database, "history-migrator", migrator_role).await;
    let runner = startup_schema::lifecycle_runner(&migrator).await.unwrap();

    // Record the shipped Wave 1 receipt; its effects predate this ledger reader.
    let wave_one = runner.manifest(lifecycle_history::WAVE_ONE_ID).unwrap();
    assert_eq!(wave_one.checksum(), SHIPPED_WAVE_ONE_CHECKSUM);
    let recorded = runner
        .apply(
            wave_one,
            SHIPPED_WAVE_ONE_CHECKSUM,
            release(),
            || async { Ok(true) },
            || async { Ok(()) },
        )
        .await
        .unwrap();
    assert_eq!(recorded["outcome"], "completed");
    let convergence = runner
        .manifest(atomic_lifecycle::MIGRATION_ID)
        .unwrap()
        .checksum();
    let applied = atomic_lifecycle::apply(&runner, &convergence, release())
        .await
        .unwrap();
    assert_eq!(applied["outcome"], "completed");
    let owner_index = runner.manifest(outbox_owner_index::ID).unwrap().checksum();
    let applied = runner
        .apply_outbox_owner_index(&owner_index, release())
        .await
        .unwrap();
    assert_eq!(applied["outcome"], "completed");

    let historical = lifecycle_history::status(&runner, &migrator, lifecycle_history::WAVE_ONE_ID)
        .await
        .unwrap();
    assert_eq!(historical["migration"], lifecycle_history::WAVE_ONE_ID);
    assert_eq!(historical["checksum"], SHIPPED_WAVE_ONE_CHECKSUM);
    assert_eq!(historical["completed"], true);
    assert_eq!(historical["writes"], false);
    assert_eq!(historical["history"][4]["migration"], warm_pool_v2::ID);
    assert_eq!(historical["history"][4]["completed"], false);

    // Plan, apply, replay and status of the same successor migration.
    let successor = runner.manifest(warm_pool_v2::ID).unwrap().checksum();
    let plan = runner.plan_warm_pool_v2().await.unwrap();
    assert_eq!(plan["checksum"], successor.as_str());
    assert_eq!(plan["postcondition_ready"], false);
    let applied = runner
        .apply_warm_pool_v2(&successor, release())
        .await
        .unwrap();
    assert_eq!(applied["outcome"], "completed");
    let replay = runner
        .apply_warm_pool_v2(&successor, release())
        .await
        .unwrap();
    assert_eq!(replay["outcome"], "already_completed");
    let status = lifecycle_history::status(&runner, &migrator, warm_pool_v2::ID)
        .await
        .unwrap();
    assert_eq!(status["migration"], warm_pool_v2::ID);
    assert_eq!(status["checksum"], successor.as_str());
    assert_eq!(status["completed"], true);

    let history = status["history"].as_array().unwrap();
    let listed: Vec<_> = history
        .iter()
        .map(|entry| entry["migration"].as_str().unwrap())
        .collect();
    assert_eq!(
        listed,
        [
            lifecycle_history::WAVE_ONE_ID,
            atomic_lifecycle::MIGRATION_ID,
            outbox_owner_index::ID,
            atomic_lifecycle::REVIVE_DRAIN_BOOTSTRAP_ID,
            warm_pool_v2::ID,
            startup_schema::ID,
        ]
    );
    let rows = database.collection::<Document>(atomic_lifecycle::LEDGER);
    for entry in history {
        let id = entry["migration"].as_str().unwrap();
        let receipt = rows
            .find_one(doc! {"_id": format!("completed:{id}")})
            .await
            .unwrap();
        assert_eq!(entry["checksum"], runner.manifest(id).unwrap().checksum());
        assert_eq!(entry["completed"], receipt.is_some(), "{id}");
        assert_eq!(entry["completion"], serde_json::to_value(&receipt).unwrap());
    }
    for (index, checksum) in [
        (0, SHIPPED_WAVE_ONE_CHECKSUM),
        (1, convergence.as_str()),
        (2, owner_index.as_str()),
        (4, successor.as_str()),
    ] {
        let completion = &history[index]["completion"];
        let id = listed[index];
        assert_eq!(history[index]["completed"], true, "{id}");
        assert_eq!(completion["_id"], format!("completed:{id}"));
        assert_eq!(completion["kind"], "completion");
        assert_eq!(completion["service"], atomic_lifecycle::SERVICE);
        assert_eq!(completion["migration"], id);
        assert_eq!(completion["checksum"], checksum);
    }
    assert_eq!(history[5]["completed"], false);
    assert!(history[5]["completion"].is_null());
    // The successor leaves every baseline receipt exactly as it was.
    let before = historical["history"].as_array().unwrap();
    assert_eq!(history[..3], before[..3]);

    // The operator CLI reads the same history through the lifecycle dispatch
    // and its isolated authority check, for the historical and a successor id.
    for id in [
        lifecycle_history::WAVE_ONE_ID,
        atomic_lifecycle::MIGRATION_ID,
    ] {
        let cli = cli_status(&migrator_uri, &name, id).await;
        assert_eq!(cli["migration"], id, "{cli}");
        assert_eq!(cli["checksum"], runner.manifest(id).unwrap().checksum());
        assert_eq!(cli["completed"], true, "{id}");
        assert_eq!(cli["writes"], false, "{id}");
        assert_eq!(cli["history"], status["history"], "{id}");
    }

    for user in ["history-operator", "history-migrator"] {
        database.run_command(doc! {"dropUser": user}).await.unwrap();
    }
    for role in [
        format!("{}_operator", atomic_lifecycle::LEDGER),
        atomic_lifecycle::role(&name, true)
            .get_str("createRole")
            .unwrap()
            .to_owned(),
    ] {
        database.run_command(doc! {"dropRole": role}).await.unwrap();
    }
    database.drop().await.unwrap();
}
