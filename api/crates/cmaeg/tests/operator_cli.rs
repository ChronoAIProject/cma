//! Real binary requests with only operator credentials and a synthetic HTTP peer.
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::post,
    Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use cmaeg_core::seal::{open_connection, MasterKeyRing};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    process::{Command, Output},
    sync::{Arc, Mutex},
    time::Duration,
};

const ORIGIN: &str = "https://operator-fixture.invalid";
const UNRESOLVED: &str = "/internal/replicas/unresolved";
const DRAIN: &str = "/internal/replicas/drain";

struct Fixture {
    spec: String,
    port: u16,
    captured: Arc<Mutex<Vec<serde_json::Value>>>,
    task: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
struct Capture {
    keys: Arc<MasterKeyRing>,
    port: u16,
    v2: bool,
    bodies: Arc<Mutex<Vec<serde_json::Value>>>,
    incarnation: [u8; 16],
    pending: Arc<Mutex<std::collections::HashMap<Vec<u8>, ChallengeEntry>>>,
}

struct ChallengeEntry {
    path: String,
    expires_at: i64,
}

impl Fixture {
    async fn new(v2: bool) -> Self {
        use ring::rand::SecureRandom;
        let mut material = [0; 32];
        ring::rand::SystemRandom::new().fill(&mut material).unwrap();
        let spec = format!("1:{}", STANDARD.encode(material));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new()
            .route(UNRESOLVED, post(capture))
            .route(DRAIN, post(capture))
            .route(
                "/internal/replicas/drain/challenge",
                post(capture_challenge),
            )
            .route(
                "/internal/replicas/unresolved/challenge",
                post(capture_challenge),
            )
            .with_state(Capture {
                keys: Arc::new(MasterKeyRing::parse(&spec).unwrap()),
                port,
                v2,
                bodies: captured.clone(),
                incarnation: *uuid::Uuid::new_v4().as_bytes(),
                pending: Default::default(),
            });
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            spec,
            port,
            captured,
            task,
        }
    }

    fn command(&self) -> Command {
        let mut command = binary();
        command
            .env("CMAEG_MASTER_KEYS", &self.spec)
            .env("CMAEG_PUBLIC_URL", ORIGIN);
        command
    }

    fn target(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn capture(
    State(state): State<Capture>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let purpose = if state.v2 {
        "cmaeg_replica_operator_v2"
    } else if uri.path() == DRAIN {
        "cmaeg_replica_drain_v1"
    } else {
        "cmaeg_replica_operator_v1"
    };
    let raw = headers["authorization"]
        .to_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap();
    let opened = open_connection(&state.keys, purpose, raw.as_bytes()).unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&opened.payload).unwrap();
    assert_eq!(payload["purpose"], purpose);
    if state.v2 {
        assert!(payload.get("port").is_none());
        let nonce: Vec<u8> = serde_json::from_value(payload["nonce"].clone()).unwrap();
        assert_eq!(nonce.len(), 16);
        assert_eq!(payload["incarnation"], serde_json::json!(state.incarnation));
        let ChallengeEntry { path, expires_at } =
            state.pending.lock().unwrap().remove(&nonce).unwrap();
        assert_eq!(path, uri.path());
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        assert!(expires_at > now);
        assert!(payload["expires_at"].as_i64().unwrap() <= expires_at);
        assert!(payload["issued_at"].as_i64().unwrap() <= now + 5);
        assert!(payload["expires_at"].as_i64().unwrap() > now);
    } else {
        assert_eq!(payload["port"], state.port);
    }
    assert_eq!(payload["method"], "POST");
    assert_eq!(payload["path"], uri.path());
    assert_eq!(
        payload["deployment"],
        format!("{:x}", Sha256::digest(ORIGIN.as_bytes()))
    );
    if state.v2 || uri.path() != DRAIN {
        assert_eq!(payload["body"], format!("{:x}", Sha256::digest(&body)));
    }
    if uri.path() == DRAIN {
        assert!(body.is_empty());
        state
            .bodies
            .lock()
            .unwrap()
            .push(serde_json::json!({"action":"drain"}));
        return StatusCode::NO_CONTENT.into_response();
    }
    let command: serde_json::Value = serde_json::from_slice(&body).unwrap();
    state.bodies.lock().unwrap().push(command.clone());
    axum::Json(serde_json::json!({"action":command["action"],"synthetic":true})).into_response()
}

async fn capture_challenge(
    State(state): State<Capture>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    assert!(state.v2, "v1 must never request a challenge");
    assert!(body.is_empty());
    let purpose = "cmaeg_replica_operator_challenge_v2";
    let raw = headers["authorization"]
        .to_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap();
    let opened = open_connection(&state.keys, purpose, raw.as_bytes()).unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&opened.payload).unwrap();
    let path = uri.path().strip_suffix("/challenge").unwrap();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    assert_eq!(payload["purpose"], purpose);
    assert_eq!(payload["method"], "POST");
    assert_eq!(payload["path"], path);
    assert_eq!(
        payload["deployment"],
        format!("{:x}", Sha256::digest(ORIGIN.as_bytes()))
    );
    let issued_at = payload["issued_at"].as_i64().unwrap();
    let expires_at = payload["expires_at"].as_i64().unwrap();
    assert!(issued_at <= now + 5);
    assert!((1..=25).contains(&(expires_at - issued_at)));
    assert!(expires_at > now);
    let challenge = *uuid::Uuid::new_v4().as_bytes();
    state.pending.lock().unwrap().insert(
        challenge.to_vec(),
        ChallengeEntry {
            path: path.into(),
            expires_at,
        },
    );
    axum::Json(serde_json::json!({"incarnation":state.incarnation,"challenge":challenge,"expires_at":expires_at})).into_response()
}

fn binary() -> Command {
    let test = std::env::current_exe().unwrap();
    let path = test
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("cmaeg{}", std::env::consts::EXE_SUFFIX));
    let mut command = Command::new(path);
    command.env_clear();
    command
}

async fn run(mut command: Command) -> Output {
    tokio::time::timeout(
        Duration::from_secs(35),
        tokio::task::spawn_blocking(move || command.output().unwrap()),
    )
    .await
    .unwrap()
    .unwrap()
}

fn commands() -> Vec<Vec<&'static str>> {
    vec![
        vec!["--replica-drain"],
        vec!["--replica-list-unresolved"],
        vec!["--replica-abandonment-audit", "--request-id", "synthetic"],
        vec![
            "--replica-abandon-unknown",
            "--dry-run",
            "--partition",
            "p",
            "--head-work",
            "w",
            "--head-version",
            "1",
            "--request-id",
            "synthetic",
            "--reason",
            "fixture",
        ],
        vec![
            "--replica-abandon-unknown",
            "--apply",
            "--partition",
            "p",
            "--head-work",
            "w",
            "--head-version",
            "1",
            "--request-id",
            "synthetic",
            "--reason",
            "fixture",
            "--plan-digest",
            "digest",
        ],
    ]
}

#[tokio::test]
async fn every_explicit_operator_command_runs_with_only_keys_and_public_url() {
    let fixture = Fixture::new(true).await;
    for args in commands() {
        let mut command = fixture.command();
        command.args(args).args(["--target-url", &fixture.target()]);
        let output = run(command).await;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let bodies = fixture.captured.lock().unwrap();
    assert_eq!(
        bodies
            .iter()
            .map(|body| body["action"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["drain", "list", "audit", "dry_run", "apply"]
    );
    assert_eq!(bodies[4]["request"]["plan_digest"], "digest");
}

#[tokio::test]
async fn explicit_target_ignores_listen_and_replica_mode_but_default_target_preserves_v1() {
    let fixture = Fixture::new(true).await;
    let legacy = Fixture::new(false).await;
    for flag in ["--replica-list-unresolved", "--replica-drain"] {
        let mut explicit = fixture.command();
        explicit
            .args([flag, "--target-url", &fixture.target()])
            .env("CMAEG_LISTEN", "invalid-and-unused")
            .env("CMAEG_REPLICAS_ENABLED", "invalid-and-unused");
        assert!(run(explicit).await.status.success());
        let mut local = legacy.command();
        local
            .arg(flag)
            .env("CMAEG_LISTEN", format!("0.0.0.0:{}", legacy.port))
            .env("CMAEG_REPLICAS_ENABLED", "true");
        assert!(run(local).await.status.success());
    }
    assert_eq!(fixture.captured.lock().unwrap().len(), 2);
    assert_eq!(legacy.captured.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn disabled_legacy_drain_needs_no_credentials_and_performs_no_request() {
    for value in [None, Some("false")] {
        let mut command = binary();
        command.arg("--replica-drain");
        if let Some(value) = value {
            command
                .env("CMAEG_REPLICAS_ENABLED", value)
                .env("CMAEG_LISTEN", "unused");
        }
        assert!(run(command).await.status.success());
    }
}

struct KeyFile(PathBuf);
impl Drop for KeyFile {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).unwrap();
    }
}

#[tokio::test]
async fn secret_file_is_supported_and_ambiguous_sources_fail_without_disclosing_secrets() {
    let fixture = Fixture::new(true).await;
    let file =
        KeyFile(std::env::temp_dir().join(format!("operator-fixture-{}", uuid::Uuid::new_v4())));
    std::fs::write(&file.0, format!("{}\n", fixture.spec)).unwrap();
    let mut command = binary();
    command
        .env("CMAEG_MASTER_KEYS_FILE", &file.0)
        .env("CMAEG_PUBLIC_URL", ORIGIN)
        .args([
            "--replica-list-unresolved",
            "--target-url",
            &fixture.target(),
        ]);
    assert!(run(command).await.status.success());
    let mut command = fixture.command();
    command.env("CMAEG_MASTER_KEYS_FILE", &file.0).args([
        "--replica-list-unresolved",
        "--target-url",
        &fixture.target(),
    ]);
    let output = run(command).await;
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("operator configuration invalid"));
    assert!(!stderr.contains(&fixture.spec));
    assert!(!stderr.contains(file.0.to_str().unwrap()));
    assert_eq!(fixture.captured.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn malformed_target_options_fail_before_configuration_or_network_access() {
    for args in commands() {
        for suffix in [
            vec!["--target-url"],
            vec!["--target-url", "ftp://operator.invalid"],
            vec![
                "--target-url",
                "https://operator.invalid",
                "--target-url",
                "https://operator.invalid",
            ],
        ] {
            let mut command = binary();
            command.args(&args).args(suffix);
            assert_eq!(run(command).await.status.code(), Some(2));
        }
    }
}

#[path = "operator_cli/challenge_tests.rs"]
mod challenge_tests;
