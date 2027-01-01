use std::path::Path;

use cma_ops::ledger_collection_command::{command, LedgerCollectionBackend, Result};
use cma_runtime_wire::runtime_ledger_collection::{CollectionObservation, CollectionRequest};
use cma_service_auth::mongodb_authority::MongoAuthorityMode;
use mongodb::{options::ClientOptions, Client, Database};

struct UnusedLedgerBackend;

#[async_trait::async_trait]
impl LedgerCollectionBackend for UnusedLedgerBackend {
    fn bind_client(&self, _: &mut ClientOptions, _: &str) {
        unreachable!("a refused request cannot configure MongoDB")
    }

    async fn verify_scope(&self, _: &Database, _: MongoAuthorityMode) -> Result<()> {
        unreachable!("a refused request cannot read database authority")
    }

    async fn observe(
        &self,
        _: &Client,
        _: &Database,
        _: &CollectionRequest,
    ) -> Result<CollectionObservation> {
        unreachable!("a refused request cannot open a snapshot")
    }
}

#[tokio::test]
async fn ledger_collection_refuses_a_relative_request_before_creating_output() {
    let destination =
        std::env::temp_dir().join(format!("ledger-collection-{}.json", uuid::Uuid::new_v4()));
    assert_eq!(
        command(
            &UnusedLedgerBackend,
            Path::new("relative-request"),
            &destination
        )
        .await,
        Err("bounded ledger collection command refused")
    );
    assert!(!destination.exists());
}

#[test]
fn ledger_command_plans_preserve_admission_and_durability() {
    use cma_ops::ledger_collection_command::{
        ledger_destination_allowed, ledger_effects, ledger_input_path_allowed,
        ledger_request_file_allowed, ledger_same_open_file, ledger_summary, ledger_truncate,
        LedgerWrite,
    };

    assert!(ledger_input_path_allowed(true, true));
    assert!(!ledger_input_path_allowed(false, true));
    assert!(!ledger_input_path_allowed(true, false));
    assert!(ledger_request_file_allowed(true, 0o100600, 5, 5));
    assert!(!ledger_request_file_allowed(true, 0o100600, 6, 5));
    assert!(!ledger_request_file_allowed(true, 0o100640, 5, 5));
    assert!(ledger_same_open_file((1, 5), (1, 5)));
    assert!(!ledger_same_open_file((1, 5), (1, 6)));
    assert!(!ledger_same_open_file((1, 5), (2, 5)));
    assert!(ledger_destination_allowed(true, true, true, true, 0o40700));
    assert!(!ledger_destination_allowed(
        true, false, true, true, 0o40700
    ));
    assert!(!ledger_destination_allowed(true, true, true, true, 0o40750));

    let plan = ledger_effects();
    assert_eq!(plan.output_mode, 0o600);
    assert_eq!(plan.observation_timeout_secs, 10);
    assert!(matches!(
        plan.writes,
        [
            LedgerWrite::Bytes,
            LedgerWrite::FileSync,
            LedgerWrite::DirectorySync
        ]
    ));
    assert!(ledger_truncate(true));
    assert!(!ledger_truncate(false));
    let summary = ledger_summary("exact-digest", 2, 7, 101);
    assert_eq!(summary.format, "runtime-ledger-authority-summary-v1");
    assert_eq!(summary.digest, "exact-digest");
    assert_eq!(
        (
            summary.groups,
            summary.dependencies_read,
            summary.source_bytes
        ),
        (2, 7, 101)
    );
    assert!(!summary.apply_authority);
}

#[tokio::test]
async fn ledger_collection_publishes_the_observed_bytes_to_a_private_file() {
    use cma_runtime_wire::runtime_ledger_collection::COLLECTION_FORMAT;
    use sha2::{Digest, Sha256};
    use std::{
        fs::{self, DirBuilder, OpenOptions},
        io::Write,
        os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
        process::Command,
        sync::Mutex,
    };

    const FIXTURE: &str = "CMA_OPS_LEDGER_TEST_DIRECTORY";
    if let Some(root) = std::env::var_os(FIXTURE) {
        struct ObservingBackend(Mutex<Vec<&'static str>>);

        #[async_trait::async_trait]
        impl LedgerCollectionBackend for ObservingBackend {
            fn bind_client(&self, _: &mut ClientOptions, database: &str) {
                assert_eq!(database, "ledger_fixture");
                self.0.lock().unwrap().push("bind");
            }

            async fn verify_scope(&self, database: &Database, _: MongoAuthorityMode) -> Result<()> {
                assert_eq!(database.name(), "ledger_fixture");
                self.0.lock().unwrap().push("verify");
                Ok(())
            }

            async fn observe(
                &self,
                _: &Client,
                database: &Database,
                request: &CollectionRequest,
            ) -> Result<CollectionObservation> {
                assert_eq!(database.name(), "ledger_fixture");
                assert_eq!(request.operation_id, uuid::Uuid::from_u128(2).to_string());
                self.0.lock().unwrap().push("observe");
                Ok(CollectionObservation {
                    format: "fixture-observation".into(),
                    request_sha256: "a".repeat(64),
                    groups: vec![],
                    evidence: vec![],
                    dependencies_read: 7,
                    source_bytes: 101,
                })
            }
        }

        let root = Path::new(&root);
        let backend = ObservingBackend(Mutex::new(Vec::new()));
        let output = root.join("observation.json");
        command(&backend, &root.join("request.json"), &output)
            .await
            .unwrap();
        assert_eq!(*backend.0.lock().unwrap(), ["bind", "verify", "observe"]);
        assert_eq!(
            fs::metadata(&output).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let json: serde_json::Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "format": "fixture-observation",
                "request_sha256": "a".repeat(64),
                "groups": [],
                "evidence": [],
                "dependencies_read": 7,
                "source_bytes": 101,
            })
        );
        return;
    }

    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("ledger-collection-{}", uuid::Uuid::new_v4()));
    DirBuilder::new().mode(0o700).create(&root).unwrap();
    let request = serde_json::json!({
        "format":COLLECTION_FORMAT,"operation_id":uuid::Uuid::from_u128(2).to_string(),
        "binding":{"format":"runtime-ledger-binding-v1","sandbox_id":"fixture-sandbox",
            "home_identity":"a".repeat(43),"generation":1,"boot_id":"b".repeat(32),
            "roots_sha256":"b".repeat(64),"source_format":"v1","archive_id":uuid::Uuid::from_u128(1).to_string(),
            "maintenance_id":"fixture-maintenance","maintenance_epoch":1,"sandbox_revision":1,
            "candidate_sha256":"c".repeat(64),"recovery_sha256":"d".repeat(64),
            "exclusion_receipt_sha256":"e".repeat(64)},
        "active_revision":1,"page_sha256":"f".repeat(64),
        "groups":[{"kind":"agent","agent_id":"fixture-agent"}],
    });
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(root.join("request.json"))
        .unwrap();
    file.write_all(&serde_json::to_vec(&request).unwrap())
        .unwrap();
    drop(file);
    let replay = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "ledger_collection_command_boundary::ledger_collection_publishes_the_observed_bytes_to_a_private_file",
            "--nocapture",
        ])
        .env(FIXTURE, &root)
        .env("CHRONO_MONGODB_URI", "mongodb://127.0.0.1:9/?directConnection=true")
        .env("CHRONO_MONGODB_DATABASE", "ledger_fixture")
        .env_remove("CHRONO_MONGODB_AUTHORITY_MODE")
        .output();
    let observed = fs::read(root.join("observation.json"));
    fs::remove_dir_all(root).unwrap();
    let replay = replay.unwrap();
    assert!(
        replay.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&replay.stdout),
        String::from_utf8_lossy(&replay.stderr)
    );
    let stdout = String::from_utf8(replay.stdout).unwrap();
    let summary: serde_json::Value = stdout
        .lines()
        .find_map(|line| serde_json::from_str(line).ok())
        .expect("the command emitted its observation summary");
    assert_eq!(summary["format"], "runtime-ledger-authority-summary-v1");
    assert_eq!(summary["dependencies_read"], 7);
    assert_eq!(summary["source_bytes"], 101);
    assert_eq!(summary["groups"], 0);
    assert_eq!(summary["apply_authority"], false);
    assert_eq!(
        summary["observation_sha256"],
        format!("{:x}", Sha256::digest(observed.unwrap()))
    );
}
