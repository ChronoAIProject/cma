use super::*;

async fn interrupted(step: &str) -> Fixture {
    let fixture = Fixture::new();
    set_failure(&fixture.config, step);
    assert!(fixture.open().await.is_err(), "{step}");
    set_failure(&fixture.config, "");
    fixture
}

fn database(fixture: &Fixture) -> PathBuf {
    let stage = fixture.config.state_root.join(STAGE);
    if stage.exists() {
        stage
    } else {
        fixture.config.state_root.join(DATABASE)
    }
    .join("ledger.sqlite3")
}

#[tokio::test]
async fn fresh_intent_completes_each_publication_boundary_and_reopens_the_same_store() {
    for step in [
        "intent",
        "barrier-0",
        "barrier-1",
        "barrier-2",
        "barrier-3",
        "barrier-4",
        "barriers",
        "renamed",
        "temporary",
        "committed",
        "intent-removal",
        "intent-consumed",
    ] {
        let fixture = interrupted(step).await;
        let intent = fixture.config.state_root.join(publication::INTENT);
        let descriptor = if intent.exists() {
            publication::FreshIntent::read(&fixture.config)
                .unwrap()
                .target
        } else {
            Descriptor::load(&fixture.config).unwrap()
        };
        let ledger = fixture.open().await.unwrap().unwrap();
        assert_eq!(ledger.store_id().await.unwrap(), descriptor.store, "{step}");
        assert!(!intent.exists(), "{step}");
        descriptor.verify(descriptor.base_markers()).unwrap();
        close(ledger).await;
        let ledger = fixture.open().await.unwrap().unwrap();
        assert_eq!(ledger.store_id().await.unwrap(), descriptor.store, "{step}");
        close(ledger).await;
    }
}

#[tokio::test]
async fn second_interruption_during_proven_publication_preserves_recovery() {
    for step in [
        "barrier-0",
        "recovery-renamed",
        "recovery-committed",
        "intent-removal",
        "intent-consumed",
    ] {
        let fixture = interrupted("intent").await;
        let descriptor = publication::FreshIntent::read(&fixture.config)
            .unwrap()
            .target;
        set_failure(&fixture.config, step);
        assert!(fixture.open().await.is_err(), "{step}");
        set_failure(&fixture.config, "");
        let ledger = fixture.open().await.unwrap().unwrap();
        assert_eq!(ledger.store_id().await.unwrap(), descriptor.store, "{step}");
        close(ledger).await;
    }
}

#[tokio::test]
async fn fresh_proof_rejects_schema_identity_and_every_effect_table_without_rewriting_database() {
    let changes = [
        "DELETE FROM metadata",
        "DELETE FROM accounting",
        "UPDATE metadata SET store_id=zeroblob(16)",
        "UPDATE metadata SET generation=x'0000000000000002'",
        "UPDATE metadata SET state_root='/other-retained-state'",
        "UPDATE metadata SET admission='import_held'",
        "UPDATE accounting SET revision=1",
        "UPDATE accounting SET reserved=1",
        "UPDATE accounting SET operations=1",
        "UPDATE accounting SET authority=1",
        "UPDATE accounting SET terminal=1",
        "INSERT INTO authority VALUES (x'0000000000000001','resource',x'0000000000000001',x'01',NULL,NULL)",
        "INSERT INTO scope_budget VALUES (x'0000000000000001',0,0)",
        "INSERT INTO mutation_scopes(scope,current_fence) VALUES ('slot',x'0000000000000001')",
        "INSERT INTO operations VALUES (x'0000000000000001','operation',x'01',0,1,NULL)",
        "INSERT INTO logical_processes VALUES (x'0000000000000001','agent','/cwd','/home')",
        "DROP TABLE mutation_receipts",
        "DROP INDEX outstanding",
        "CREATE TRIGGER unexpected AFTER UPDATE ON accounting BEGIN SELECT 1; END",
    ];
    for step in ["intent", "committed"] {
        for change in changes {
            let fixture = interrupted(step).await;
            let path = database(&fixture);
            let db = rusqlite::Connection::open(&path).unwrap();
            db.execute_batch(change).unwrap();
            db.close().unwrap();
            let before = std::fs::read(&path).unwrap();
            let intent = fixture.config.state_root.join(publication::INTENT);
            let intent_before = std::fs::read(&intent).unwrap();
            let error = fixture.open().await.err().unwrap();
            assert_eq!(
                error.code, "mutation_ledger_format_hold",
                "{step}: {change}"
            );
            assert_eq!(std::fs::read(&path).unwrap(), before, "{step}: {change}");
            assert_eq!(std::fs::read(&intent).unwrap(), intent_before);
        }
    }
}

#[tokio::test]
async fn intent_cannot_normalize_an_older_database_generation() {
    let mut fixture = Fixture::new();
    fixture.config.generation = 2;
    set_failure(&fixture.config, "intent");
    assert!(fixture.open().await.is_err());
    set_failure(&fixture.config, "");
    let path = database(&fixture);
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute("UPDATE metadata SET generation=x'0000000000000001'", [])
        .unwrap();
    db.close().unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(fixture.open().await.is_err());
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[tokio::test]
async fn malformed_foreign_or_unsafe_intent_and_unknown_artifacts_remain_held() {
    use std::os::unix::fs::PermissionsExt;
    for kind in [
        "partial-intent",
        "foreign-store",
        "foreign-home",
        "future-generation",
        "mode",
        "hardlink",
        "unknown",
        "journal",
        "retirement",
        "barrier",
        "partial-generation",
    ] {
        let fixture = interrupted("barrier-0").await;
        let intent = fixture.config.state_root.join(publication::INTENT);
        match kind {
            "partial-intent" => std::fs::write(&intent, b"{\"version\":").unwrap(),
            "foreign-store" | "foreign-home" | "future-generation" => {
                let mut modified = publication::FreshIntent::read(&fixture.config).unwrap();
                match kind {
                    "foreign-store" => modified.target.store = uuid::Uuid::new_v4().to_string(),
                    "foreign-home" => modified.target.home = "b".repeat(43),
                    _ => modified.target.born = 2,
                }
                std::fs::write(&intent, modified.bytes().unwrap()).unwrap();
            }
            "mode" => {
                std::fs::set_permissions(&intent, std::fs::Permissions::from_mode(0o640)).unwrap()
            }
            "hardlink" => std::fs::hard_link(&intent, fixture.root.join("another-link")).unwrap(),
            "unknown" => {
                std::fs::write(fixture.config.state_root.join("unexplained"), b"retained").unwrap()
            }
            "journal" => std::fs::write(
                database(&fixture).with_file_name("ledger.sqlite3-journal"),
                b"retained",
            )
            .unwrap(),
            "retirement" => std::fs::write(
                fixture
                    .config
                    .state_root
                    .join("mutation-retirement-v1.current.json"),
                b"retained",
            )
            .unwrap(),
            "barrier" => std::fs::write(
                fixture
                    .config
                    .checkpoint_root
                    .join("runtime-state")
                    .join(BARRIER),
                b"retained",
            )
            .unwrap(),
            _ => {
                std::fs::create_dir(fixture.config.state_root.join("process-generation-2")).unwrap()
            }
        }
        let before = std::fs::read(&intent).unwrap();
        let db_before = std::fs::read(database(&fixture)).unwrap();
        assert!(fixture.open().await.is_err(), "{kind}");
        assert_eq!(std::fs::read(&intent).unwrap(), before, "{kind}");
        assert_eq!(
            std::fs::read(database(&fixture)).unwrap(),
            db_before,
            "{kind}"
        );
        assert!(!fixture.config.state_root.join(MANIFEST).exists());
    }
}

#[tokio::test]
async fn actual_supervisor_consumes_intent_before_accepting_installation() {
    let fixture = interrupted("temporary").await;
    let supervisor = crate::supervisor::Supervisor::start(
        fixture.config.clone(),
        crate::writer_fence::SupervisorBoundary::default(),
    )
    .await
    .unwrap();
    assert!(!fixture.config.state_root.join(publication::INTENT).exists());
    let (status, body) = bootstrap(&fixture, &supervisor).await;
    assert_eq!(status, 200, "{body}");
    let reply: cma_runtime_wire::wire::v4::BootstrapRuntimeResponse =
        serde_json::from_value(body).unwrap();
    assert_eq!(reply.authority_fence, 1);
    assert_eq!(reply.receipt.rt_op_id, "b".repeat(64));
}

pub(super) fn replace_path(config: &RuntimeConfig, phase: &str) {
    let selected = FAIL.lock().unwrap().get(&config.state_root).cloned();
    if selected.as_deref() != Some(&format!("replace-{phase}")) {
        return;
    }
    let source = if config.state_root.join(STAGE).exists() {
        STAGE
    } else {
        DATABASE
    };
    let path = config.state_root.join(source);
    std::fs::rename(&path, config.state_root.join("retained-original-database")).unwrap();
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("foreign-bytes"), b"do-not-change").unwrap();
}

#[tokio::test]
async fn replaced_verified_database_never_publishes_or_consumes_its_proof() {
    for step in ["intent", "renamed"] {
        let fixture = interrupted(step).await;
        let original = std::fs::read(database(&fixture)).unwrap();
        let intent = fixture.config.state_root.join(publication::INTENT);
        let intent_before = std::fs::read(&intent).unwrap();
        set_failure(&fixture.config, "replace-verified");
        assert!(fixture.open().await.is_err());
        set_failure(&fixture.config, "");
        let foreign = if step == "intent" { STAGE } else { DATABASE };
        assert_eq!(
            std::fs::read(
                fixture
                    .config
                    .state_root
                    .join(foreign)
                    .join("foreign-bytes")
            )
            .unwrap(),
            b"do-not-change"
        );
        assert_eq!(
            std::fs::read(
                fixture
                    .config
                    .state_root
                    .join("retained-original-database/ledger.sqlite3")
            )
            .unwrap(),
            original
        );
        assert_eq!(std::fs::read(&intent).unwrap(), intent_before);
        assert!(!fixture.config.state_root.join(MANIFEST).exists());
    }
    for phase in ["renamed", "committed"] {
        let fixture = interrupted("intent").await;
        set_failure(&fixture.config, &format!("replace-{phase}"));
        assert!(fixture.open().await.is_err());
        set_failure(&fixture.config, "");
        assert!(fixture.config.state_root.join(publication::INTENT).exists());
        assert_eq!(
            std::fs::read(
                fixture
                    .config
                    .state_root
                    .join(DATABASE)
                    .join("foreign-bytes")
            )
            .unwrap(),
            b"do-not-change"
        );
        assert_eq!(
            fixture.config.state_root.join(MANIFEST).exists(),
            phase == "committed"
        );
    }
}

pub(super) fn make_historical_schema(database: &rusqlite::Connection) {
    database
        .execute_batch(
            "PRAGMA auto_vacuum=NONE; VACUUM;
         DROP TABLE mutation_receipts; DROP TABLE mutation_origins; DROP TABLE mutation_scopes;
         CREATE TABLE cleanup_budget (
    scope BLOB NOT NULL CHECK(length(scope) = 8),
    resource TEXT NOT NULL CHECK(length(resource) BETWEEN 1 AND 65536),
    available INTEGER NOT NULL CHECK(available IN (0,1)),
    PRIMARY KEY(scope, resource)
) STRICT, WITHOUT ROWID;
         PRAGMA user_version=2;",
        )
        .unwrap();
}

#[tokio::test]
async fn v4_ring_migration_keeps_authority_after_interrupted_conversion() {
    for step in [
        "conversion-copied",
        "conversion-upgraded",
        "conversion-intent",
        "conversion-predecessor",
        "conversion-target",
        "conversion-temporary",
        "conversion-committed",
        "conversion-consumed",
    ] {
        let fixture = Fixture::new();
        let ledger = fixture.open().await.unwrap().unwrap();
        let operation = operation();
        ledger
            .admit(u64::MAX, vec![operation.clone()])
            .await
            .unwrap();
        let started = ledger.begin(operation.clone()).await.unwrap().record;
        let store_id = ledger.store_id().await.unwrap();
        close(ledger).await;

        let root = &fixture.config.state_root;
        let source = Descriptor::load(&fixture.config).unwrap().historical();
        for marker in source
            .base_markers()
            .into_iter()
            .chain([root.join(MANIFEST)])
        {
            std::fs::write(marker, source.bytes().unwrap()).unwrap();
        }
        let original_database = root.join(DATABASE).join("ledger.sqlite3");
        let database = rusqlite::Connection::open(&original_database).unwrap();
        let read_fence = |db: &rusqlite::Connection| -> Vec<u8> {
            db.query_row("SELECT high_water FROM authority", [], |row| row.get(0))
                .unwrap()
        };
        assert_eq!(read_fence(&database), u64::MAX.to_be_bytes());
        make_historical_schema(&database);
        database
            .execute_batch(
                "CREATE TABLE free_pages (payload BLOB);
             INSERT INTO free_pages VALUES (zeroblob(524288)); DROP TABLE free_pages;",
            )
            .unwrap();
        database.close().unwrap();
        let source_bytes = std::fs::read(&original_database).unwrap();

        set_failure(&fixture.config, step);
        assert!(fixture.open().await.is_err(), "{step}");
        set_failure(&fixture.config, "");
        let retained = root.join(publication::PREDECESSOR).join("ledger.sqlite3");
        let recoverable = if retained.exists() {
            &retained
        } else {
            &original_database
        };
        assert_eq!(std::fs::read(recoverable).unwrap(), source_bytes, "{step}");
        if step == "conversion-temporary" {
            let temporary = root.join(".mutation-ledger-ring.current.tmp");
            let bytes = std::fs::read(&temporary).unwrap();
            std::fs::write(&temporary, &bytes[..bytes.len() / 2]).unwrap();
        }

        let ledger = fixture.open().await.unwrap().unwrap();
        assert_eq!(ledger.store_id().await.unwrap(), store_id, "{step}");
        let resumed = ledger.begin(operation).await.unwrap().record;
        assert_eq!(
            resumed.operation().operation_id,
            started.operation().operation_id,
            "{step}"
        );
        assert_eq!(
            resumed.operation().request_sha256,
            started.operation().request_sha256,
            "{step}"
        );
        assert_eq!(
            serde_json::to_value(resumed).unwrap()["status"],
            "started",
            "{step}"
        );
        close(ledger).await;
        let database = rusqlite::Connection::open(&original_database).unwrap();
        crate::ledger_storage::require_incremental(&database).unwrap();
        assert_eq!(read_fence(&database), u64::MAX.to_be_bytes(), "{step}");
        assert!(
            std::fs::metadata(&original_database).unwrap().len() < source_bytes.len() as u64,
            "{step}"
        );
        assert_eq!(std::fs::read(retained).unwrap(), source_bytes, "{step}");
        assert!(
            !root.join(publication::CONVERSION_INTENT).exists(),
            "{step}"
        );
    }
}

pub(super) async fn bootstrap(
    fixture: &Fixture,
    supervisor: &Arc<crate::supervisor::Supervisor>,
) -> (axum::http::StatusCode, serde_json::Value) {
    use axum::{body::Body, http::Request};
    use serde_json::json;
    use tower::ServiceExt;

    let token = "1".repeat(64);
    let auth = crate::control_auth::ControlAuth::from_token(token.clone()).unwrap();
    let router = crate::link::router(Arc::clone(supervisor)).layer(
        axum::middleware::from_fn_with_state(auth, crate::control_auth::authenticate),
    );
    let request = json!({
        "authority_fence": 1,
        "provenance": {
            "originating_fence": 1,
            "runtime": {
                "sandbox_id": fixture.config.sandbox_id,
                "generation": fixture.config.generation,
                "home_identity": fixture.config.home_identity,
                "boot_id": supervisor.boot_id(),
            },
        },
        "request": {
            "rt_op_id": "b".repeat(64),
            "credential": {"value": "fixture-only", "custody_generation": 1},
            "install": {"commands": [], "timeout_s": 5, "total_timeout_s": 10, "output_limit": 1024},
            "default_workspace": {
                "workspace_id": "default-workspace", "name": "default-project",
                "source": {"type": "init"}, "clone_depth": 1,
            },
        },
    });
    let response = router
        .oneshot(
            Request::post(cma_runtime_wire::wire::v4::BOOTSTRAP_RUNTIME_PATH)
                .header("content-type", "application/json")
                .header("x-cma-runtime-token", token)
                .body(Body::from(serde_json::to_vec(&request).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, 1024 * 1024).await.unwrap();
    (parts.status, serde_json::from_slice(&bytes).unwrap())
}
