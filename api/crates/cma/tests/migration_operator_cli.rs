use cma_service_migrations::atomic_lifecycle::{LEDGER, MIGRATION_ID};
use mongodb::bson::{doc, Document};
use mongodb::Client;
use std::process::Output;
use tokio::process::Command;
use url::Url;

async fn cli(uri: &Url, database: &str, mode: &str, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cma"))
        .args(arguments)
        .env_clear()
        .env("CHRONO_MONGODB_DATABASE", database)
        .env("CHRONO_MONGODB_URI", uri.as_str())
        .env("CHRONO_MONGODB_AUTHORITY_MODE", mode)
        .output()
        .await
        .unwrap()
}

fn assert_refused(result: Output, reason: &str) {
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains(reason), "{stderr}");
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB"]
async fn activation_checks_database_privileges_and_records_the_shared_principal() {
    let admin_uri =
        Url::parse(&std::env::var("CMA_AUTHENTICATED_TEST_MONGODB_URI").unwrap()).unwrap();
    let admin = Client::with_uri_str(admin_uri.as_str()).await.unwrap();
    let insufficient = Some("migration database authority is insufficient");
    for (roles, mode, refusal) in [
        (vec!["dbAdmin"], "shared-schema", insufficient),
        (vec![], "shared-schema", insufficient),
        (
            vec!["readWrite", "dbAdmin"],
            "isolated",
            Some("migration credential has unreviewed authority"),
        ),
        (vec!["readWrite"], "shared-schema", None),
        (vec!["readWrite", "dbAdmin"], "shared-schema", None),
    ] {
        let db = admin.database(&format!(
            "migration_operator_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let password = uuid::Uuid::new_v4().simple().to_string();
        db.run_command(doc! {"createUser":"operator", "pwd":&password, "roles":roles})
            .await
            .unwrap();
        let mut uri = admin_uri.clone();
        uri.set_username("operator").unwrap();
        uri.set_password(Some(&password)).unwrap();
        uri.query_pairs_mut()
            .clear()
            .extend_pairs(
                admin_uri
                    .query_pairs()
                    .filter(|(key, _)| !key.eq_ignore_ascii_case("authSource")),
            )
            .append_pair("authSource", db.name());
        let activate = cli(
            &uri,
            db.name(),
            mode,
            &[
                "--migration-activate",
                MIGRATION_ID,
                "fixture writers drained",
            ],
        )
        .await;
        let reconcile = cli(
            &uri,
            db.name(),
            mode,
            &[
                "--migration-reconcile",
                MIGRATION_ID,
                "attempt",
                "1",
                "command",
                "fixture drain",
            ],
        )
        .await;
        let activation = db
            .collection::<Document>(LEDGER)
            .find_one(doc! {"_id":"activation"})
            .await
            .unwrap();
        if let Some(reason) = refusal {
            assert_refused(activate, reason);
            assert_refused(reconcile, reason);
            assert!(activation.is_none());
        } else {
            assert!(
                activate.status.success(),
                "{}",
                String::from_utf8_lossy(&activate.stderr)
            );
            assert_refused(reconcile, "pending command or expired fence changed");
            let activation = activation.unwrap();
            assert_eq!(
                activation.get_document("operator").unwrap(),
                &doc! {"user":"operator", "db":db.name()}
            );
            assert_eq!(
                activation.get_str("evidence").unwrap(),
                "fixture writers drained"
            );
        }
        db.run_command(doc! {"dropUser":"operator"}).await.unwrap();
        db.drop().await.unwrap();
    }
}
