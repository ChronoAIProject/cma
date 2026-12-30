//! Explicit operator-only commands. Output contains only aggregate state.
use super::{
    Inventory, MongoDocumentHooks, MongoDocumentQuotaStore, MAX_MANIFEST_BYTES, QUOTA_COLLECTION,
};
use crate::rules::{self, QuotaCliAction};
use mongodb::Database;
use std::{future::Future, io::Read, sync::Arc, time::Duration};

// formal: core — Project the first argument to the document quota command recognizer. | rules::quota_cli_requested
pub fn is_command(arguments: &[String]) -> bool {
    rules::quota_cli_requested(arguments.first().map(String::as_str))
}

/// Validate the command and any manifest before asking the host for an authorized database.
// formal: blocked — tokio::time::timeout enforces the fixed deadline around manifest load, host connection and quota effects.
pub async fn command(
    arguments: &[String],
    database: impl Future<Output = Result<Database, &'static str>>,
    hooks: Arc<dyn MongoDocumentHooks>,
) -> Result<serde_json::Value, &'static str> {
    tokio::time::timeout(Duration::from_secs(60), execute(arguments, database, hooks))
        .await
        .map_err(|_| "quota command deadline; retain the original manifest and resume after inspecting status")?
}

enum Action<'a> {
    Status,
    Prepare(&'a str),
    Bind {
        activation: &'a str,
        inventory: &'a str,
        namespace: &'a str,
    },
    Install(Inventory, bool),
}

// formal: blocked — std::fs::File supplies manifest contents before the host database future runs. MongoDB list_collection_names supplies the inventory and the quota port performs the chosen operation before reading status.
async fn execute(
    arguments: &[String],
    database: impl Future<Output = Result<Database, &'static str>>,
    hooks: Arc<dyn MongoDocumentHooks>,
) -> Result<serde_json::Value, &'static str> {
    let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
    let rules::QuotaCliPlan { action, dry_run } = rules::quota_cli_plan(&arguments)?;
    let action = match action {
        QuotaCliAction::Status => Action::Status,
        QuotaCliAction::Prepare(activation) => Action::Prepare(activation),
        QuotaCliAction::Bind {
            activation,
            inventory,
            namespace,
        } => Action::Bind {
            activation,
            inventory,
            namespace,
        },
        QuotaCliAction::Install { path, apply } => Action::Install(read_inventory(path)?, apply),
    };
    let database = database.await?;
    let collections = database
        .list_collection_names()
        .await
        .map_err(|_| "database collection inventory unavailable")?;
    rules::quota_cli_collection(&collections, QUOTA_COLLECTION)?;
    let store = MongoDocumentQuotaStore::new(&database, true, hooks);
    match action {
        Action::Status => {},
        Action::Bind { activation, inventory, namespace } => store
            .bind_storage(activation, inventory, namespace)
            .await
            .map_err(|_| "storage binding refused; verify the original inventory and storage namespace")?,
        Action::Prepare(activation) => store
            .prepare(activation)
            .await
            .map_err(|_| "source-write fence refused; inspect retained activation state")?,
        Action::Install(inventory, apply) => store
            .install(&database, &inventory, apply)
            .await
            .map_err(|_| "baseline import refused; keep source writes fenced and retain the original inventory")?,
    }
    store.cli_status(dry_run).await
}

// formal: blocked — std::fs::File::open and Read::take supply at most one byte beyond the manifest limit to the Serde parser.
fn read_inventory(path: &str) -> Result<Inventory, &'static str> {
    let file = std::fs::File::open(path).map_err(|_| "inventory file unavailable")?;
    let mut bytes = Vec::new();
    file.take(MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "inventory file unreadable")?;
    Inventory::parse(&bytes).map_err(|_| "invalid or incomplete bounded inventory")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mongo_store::test_hooks::TestHooks;

    #[tokio::test]
    async fn command_refuses_invalid_arguments_and_manifest_before_polling_database() {
        let missing_file = std::env::temp_dir().join(format!("cma-quota-{}", uuid::Uuid::new_v4()));
        let path = missing_file.to_str().unwrap();
        for (arguments, expected) in [
            (
                vec!["--document-quota-install", path],
                "unsupported document quota command; installation requires explicit --dry-run or --apply",
            ),
            (
                vec!["--document-quota-install", path, "--apply"],
                "inventory file unavailable",
            ),
        ] {
            let arguments: Vec<_> = arguments.into_iter().map(str::to_owned).collect();
            assert!(is_command(&arguments));
            let database = std::future::poll_fn(|_| panic!("refused command polled the database future"));
            assert_eq!(command(&arguments, database, Arc::new(TestHooks)).await, Err(expected));
        }
    }

    #[tokio::test]
    #[ignore = "requires disposable MongoDB replica set"]
    async fn document_quota_cli_checks_collection_and_reports_prepare_status() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB required");
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let database = client.database(&format!("cma_quota_cli_{}", uuid::Uuid::new_v4().simple()));
        let status = ["--document-quota-status".to_owned()];
        assert_eq!(
            command(&status, async { Ok(database.clone()) }, Arc::new(TestHooks)).await,
            Err("deploy compatible readers and initialize the quota collection first")
        );
        database.create_collection(QUOTA_COLLECTION).await.unwrap();
        assert_eq!(
            command(&status, async { Ok(database.clone()) }, Arc::new(TestHooks)).await,
            Ok(serde_json::json!({"phase": "unprepared", "dry_run": false}))
        );
        let arguments = [
            "--document-quota-prepare",
            "f0e1d2c3-0405-0607-0809-101112131415",
        ]
        .map(str::to_owned);
        assert_eq!(
            command(
                &arguments,
                async { Ok(database.clone()) },
                Arc::new(TestHooks)
            )
            .await,
            Ok(
                serde_json::json!({"phase": "preparing", "dry_run": false, "installed_rows": 0, "baseline_rows": 0})
            )
        );
        database.drop().await.unwrap();
    }
}
