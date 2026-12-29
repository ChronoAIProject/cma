use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::{to_bytes, Body, Bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use cma_runtime_wire::runtime_bootstrap::{
    validate_bootstrap_receipt_for_home, validate_reopen_batch_receipt,
};
use cma_runtime_wire::wire::v4::*;
use cma_runtime_wire::wire::FencedRequest;
use serde::{de::DeserializeOwned, Serialize};
use tower::ServiceExt as _;

use super::{Phase, RuntimeConfig, Supervisor, SupervisorBoundary};

const HOME_IDENTITY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

pub(super) struct Fixture {
    pub(super) root: PathBuf,
    pub(super) config: RuntimeConfig,
}

impl Fixture {
    pub(super) fn new() -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("cma-retained-{}", uuid::Uuid::new_v4()));
        let transfer = root.join("transfer");
        let mut config = RuntimeConfig::for_test(root.join("home"));
        config.home_identity = Some(HOME_IDENTITY.into());
        config.checkpoint_root = transfer.join("cma-checkpoints");
        config
            .process_env
            .insert("TMPDIR".into(), transfer.to_str().unwrap().into());
        for path in [&config.home, &config.state_root, &transfer] {
            std::fs::create_dir_all(path).unwrap();
        }
        Self { root, config }
    }

    pub(super) async fn start(&self) -> Arc<Supervisor> {
        Supervisor::start(self.config.clone(), SupervisorBoundary::default())
            .await
            .unwrap()
    }

    async fn try_restart(&self) -> crate::failure::Result<Arc<Supervisor>> {
        use std::time::Duration;

        // The previous SQLite worker releases writer custody asynchronously after drop.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match Supervisor::start(self.config.clone(), SupervisorBoundary::default()).await {
                    Err(error) if error.code == "mutation_ledger_writer_held" => {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    result => return result,
                }
            }
        })
        .await
        .expect("the previous runtime ledger writer released custody")
    }

    async fn restart(&self) -> Arc<Supervisor> {
        self.try_restart().await.unwrap()
    }

    pub(super) fn request<T>(
        &self,
        supervisor: &Supervisor,
        fence: u64,
        payload: T,
    ) -> FencedRequest<T> {
        FencedRequest::new_v4(
            fence,
            payload,
            MutationProvenance {
                originating_fence: fence,
                runtime: RuntimeIdentity {
                    sandbox_id: self.config.sandbox_id.clone(),
                    generation: self.config.generation,
                    home_identity: HOME_IDENTITY.into(),
                    boot_id: supervisor.boot_id().into(),
                },
                workspace_id: None,
            },
        )
    }

    fn install_path(&self) -> PathBuf {
        self.config
            .checkpoint_root
            .join("runtime-state/install-v2.json")
    }

    fn binding_path(&self) -> PathBuf {
        self.config.state_root.join("home-binding/binding.json")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).expect("remove retained-home fixture");
    }
}

pub(super) fn credential() -> CredentialPlan {
    CredentialPlan {
        value: cma_runtime_wire::runtime::RuntimeCredential::new("fixture-only"),
        custody_generation: Some(1),
        github_route: None,
    }
}

pub(super) fn bootstrap(operation: u64, commands: Vec<String>) -> BootstrapRuntimePayload {
    BootstrapRuntimePayload {
        rt_op_id: format!("{operation:064x}"),
        credential: credential(),
        install: CommandPlan {
            commands,
            timeout_seconds: 5,
            total_timeout_seconds: 10,
            output_limit_bytes: 1024,
        },
        default_workspace: WorkspacePlan {
            workspace_id: "workspace-original".into(),
            name: "project".into(),
            source: cma_runtime_wire::workspace::WorkspaceSource::Init,
            clone_depth: 1,
            repository_connection_id: None,
        },
    }
}

pub(super) async fn post(
    supervisor: &Arc<Supervisor>,
    route: &str,
    request: &impl Serialize,
) -> (StatusCode, Bytes) {
    post_with_headers(supervisor, route, request, HeaderMap::new()).await
}

pub(super) async fn post_with_headers(
    supervisor: &Arc<Supervisor>,
    route: &str,
    request: &impl Serialize,
    headers: HeaderMap,
) -> (StatusCode, Bytes) {
    let token = "1".repeat(64);
    let auth = crate::control_auth::ControlAuth::from_token(token.clone()).unwrap();
    let mut request = Request::post(route)
        .header("x-cma-runtime-token", token)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(request).unwrap()))
        .unwrap();
    request.headers_mut().extend(headers);
    let response = crate::link::router(supervisor.clone())
        .layer(axum::middleware::from_fn_with_state(
            auth,
            crate::control_auth::authenticate,
        ))
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    (status, body)
}

pub(super) async fn receipt<T: DeserializeOwned>(
    supervisor: &Arc<Supervisor>,
    route: &str,
    request: &impl Serialize,
) -> T {
    let (status, body) = post(supervisor, route, request).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn v4_bootstrap_replays_one_home_binding_after_reply_loss() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    let mut request = fixture.request(
        &supervisor,
        4,
        bootstrap(1, vec!["printf 'ran\\n' >> installation-runs".into()]),
    );
    let binding_before = std::fs::read(fixture.binding_path()).unwrap();
    let first: BootstrapRuntimeResponse =
        receipt(&supervisor, BOOTSTRAP_RUNTIME_PATH, &request).await;
    validate_bootstrap_receipt_for_home(&request, &first, &fixture.config.home).unwrap();
    let installation = std::fs::read(fixture.install_path()).unwrap();
    let state: serde_json::Value = serde_json::from_slice(&installation).unwrap();
    assert_eq!(state["request"]["operation_id"], request.request.rt_op_id);
    assert_eq!(state["state"], "completed");
    assert!(!String::from_utf8_lossy(&installation).contains("fixture-only"));

    // Model a lost response by withholding the first reply from the retry.
    // A new writer advances only the authority envelope.
    request.authority_fence = 5;
    let replay: BootstrapRuntimeResponse =
        receipt(&supervisor, BOOTSTRAP_RUNTIME_PATH, &request).await;
    validate_bootstrap_receipt_for_home(&request, &replay, &fixture.config.home).unwrap();
    assert_eq!(replay.receipt, first.receipt);
    assert_eq!(replay.authority_fence, 5);
    assert_eq!(
        std::fs::read(fixture.binding_path()).unwrap(),
        binding_before
    );
    assert_eq!(std::fs::read(fixture.install_path()).unwrap(), installation);
    assert_eq!(
        std::fs::read(fixture.config.home.join("installation-runs")).unwrap(),
        b"ran\n"
    );
    assert!(Path::new(&replay.receipt.default_workspace.path).is_dir());

    request.authority_fence = 4;
    let (status, body) = post(&supervisor, BOOTSTRAP_RUNTIME_PATH, &request).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_slice::<MutationRefusal>(&body).unwrap(),
        MutationRefusal::StaleFence { current_fence: 5 }
    );
    request.authority_fence = 5;
    request
        .request
        .install
        .commands
        .push("touch unexpected".into());
    assert!(!post(&supervisor, BOOTSTRAP_RUNTIME_PATH, &request)
        .await
        .0
        .is_success());
    assert!(!fixture.config.home.join("unexpected").exists());
}

#[tokio::test]
async fn v4_bootstrap_replays_install_and_default_workspace_once() {
    let mut fixture = Fixture::new();
    let original = fixture.start().await;
    let mut request = fixture.request(
        &original,
        4,
        bootstrap(2, vec!["printf 'ran\\n' >> installation-runs".into()]),
    );
    let first: BootstrapRuntimeResponse =
        receipt(&original, BOOTSTRAP_RUNTIME_PATH, &request).await;
    let install_bytes = std::fs::read(fixture.install_path()).unwrap();
    drop(original);

    fixture.config.generation += 1;
    let successor = fixture.restart().await;
    assert_eq!(successor.phase().await, Phase::Installed);
    let original_identity = &request.provenance.as_ref().unwrap().runtime;
    assert_ne!(successor.boot_id(), original_identity.boot_id);
    assert!(!post(&successor, BOOTSTRAP_RUNTIME_PATH, &request)
        .await
        .0
        .is_success());
    let provenance = request.provenance.as_mut().unwrap();
    provenance.runtime.generation = fixture.config.generation;
    provenance.runtime.boot_id = successor.boot_id().into();
    request.authority_fence = 5;
    let replay: BootstrapRuntimeResponse =
        receipt(&successor, BOOTSTRAP_RUNTIME_PATH, &request).await;
    validate_bootstrap_receipt_for_home(&request, &replay, &fixture.config.home).unwrap();
    assert_eq!(replay.receipt, first.receipt);
    assert_eq!(
        std::fs::read(fixture.install_path()).unwrap(),
        install_bytes
    );
    assert_eq!(
        std::fs::read(fixture.config.home.join("installation-runs")).unwrap(),
        b"ran\n"
    );
}

#[tokio::test]
async fn v4_bootstrap_failure_cleans_and_leaves_proxy_inactive() {
    let mut fixture = Fixture::new();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = socket.local_addr().unwrap();
    drop(socket);
    fixture.config.model_proxy = Some(crate::config::ProxyConfig {
        bind: proxy,
        upstream: "http://127.0.0.1:1".into(),
        role: "model",
    });
    let supervisor = fixture.start().await;
    let commands = vec![
        format!(
            "if (exec 3<>/dev/tcp/127.0.0.1/{}) 2>/dev/null; then exit 12; fi",
            proxy.port()
        ),
        "touch failed-command-started; exit 17".into(),
    ];
    let request = fixture.request(&supervisor, 3, bootstrap(3, commands));
    let (status, body) = post(&supervisor, BOOTSTRAP_RUNTIME_PATH, &request).await;
    assert!(!status.is_success());
    assert!(String::from_utf8_lossy(&body).contains("command_failed"));
    assert!(fixture.config.home.join("failed-command-started").exists());
    assert!(!fixture.config.home.join("project").exists());
    assert!(supervisor.credential.current().await.is_none());
    assert!(tokio::net::TcpStream::connect(proxy).await.is_err());
    assert_eq!(supervisor.phase().await, Phase::Provisioned);
    let (replay_status, replay_body) = post(&supervisor, BOOTSTRAP_RUNTIME_PATH, &request).await;
    assert_eq!((replay_status, replay_body), (status, body));
}

#[tokio::test]
async fn retained_installation_refuses_incomplete_or_mismatched_historical_authority() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    drop(supervisor);
    let mut binding: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.binding_path()).unwrap()).unwrap();
    let inherited = serde_json::json!({
        "state": "inherited", "version": 2, "sandbox_id": fixture.config.sandbox_id,
        "receipt": {
            "operation_id": "historical-install", "request_sha256": "a".repeat(64),
            "restore_request_sha256": "b".repeat(64), "installation_inherited": true
        }
    });
    std::fs::write(
        fixture.install_path(),
        serde_json::to_vec(&inherited).unwrap(),
    )
    .unwrap();
    for (digest, completed, expected) in [
        ("b".repeat(64), false, "install_state_invalid"),
        ("c".repeat(64), true, "persistent_home_invalid"),
    ] {
        binding["restore"] = serde_json::json!({"request_sha256": digest, "completed": completed});
        std::fs::write(
            fixture.binding_path(),
            serde_json::to_vec(&binding).unwrap(),
        )
        .unwrap();
        let result = fixture.try_restart().await;
        assert_eq!(
            result
                .err()
                .expect("requires exact historical authority")
                .code,
            expected
        );
    }
    binding["restore"] = serde_json::json!({"request_sha256": "b".repeat(64), "completed": true});
    std::fs::write(
        fixture.binding_path(),
        serde_json::to_vec(&binding).unwrap(),
    )
    .unwrap();
    let supervisor = fixture.restart().await;
    assert_eq!(supervisor.phase().await, Phase::Installed);
    let request = fixture.request(
        &supervisor,
        7,
        RestoreAndReopenBatchPayload {
            rt_op_id: format!("{:064x}", 4),
            credential: credential(),
            pending_dir_tombstones: vec![],
            agents: vec![],
        },
    );
    let response: RestoreAndReopenBatchResponse =
        receipt(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
    validate_reopen_batch_receipt(&request, &response).unwrap();
    assert_eq!(supervisor.phase().await, Phase::Credentialed);
}

#[tokio::test]
async fn retained_contents_without_installation_cannot_activate_credentials() {
    let fixture = Fixture::new();
    let marker = fixture.config.home.join("retained-content");
    std::fs::write(&marker, b"retained").unwrap();
    let supervisor = fixture.start().await;
    let request = fixture.request(
        &supervisor,
        7,
        RestoreAndReopenBatchPayload {
            rt_op_id: format!("{:064x}", 5),
            credential: credential(),
            pending_dir_tombstones: vec![],
            agents: vec![],
        },
    );
    let (status, body) = post(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
    assert!(!status.is_success());
    assert!(String::from_utf8_lossy(&body).contains("retained_installation_unconfirmed"));
    assert_eq!(std::fs::read(marker).unwrap(), b"retained");
    assert!(supervisor.credential.current().await.is_none());
}

#[tokio::test]
async fn v4_bootstrap_and_readyz_return_while_desktop_probe_waits() {
    let fixture = Fixture::new();
    let supervisor = Supervisor::start_with_stalled_desktop(fixture.config.clone())
        .await
        .unwrap();
    let readiness = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        crate::link::router(supervisor.clone())
            .oneshot(Request::get("/readyz").body(Body::empty()).unwrap()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(readiness.status(), StatusCode::OK);
    let request = fixture.request(&supervisor, 1, bootstrap(6, vec![]));
    let response: BootstrapRuntimeResponse = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        receipt(&supervisor, BOOTSTRAP_RUNTIME_PATH, &request),
    )
    .await
    .unwrap();
    validate_bootstrap_receipt_for_home(&request, &response, &fixture.config.home).unwrap();
    assert_eq!(
        supervisor.desktop_state(),
        Some(crate::desktop_process::DesktopState::Starting)
    );
}

#[tokio::test]
async fn proxy_is_absent_during_install_and_binds_after_credential() {
    let mut fixture = Fixture::new();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = socket.local_addr().unwrap();
    drop(socket);
    fixture.config.model_proxy = Some(crate::config::ProxyConfig {
        bind: proxy,
        upstream: "http://127.0.0.1:1".into(),
        role: "model",
    });
    for key in ["CHRONO_INSTALL_FIXTURE", "NYXID_INSTALL_FIXTURE"] {
        fixture
            .config
            .process_env
            .insert(key.into(), "fixture".into());
    }
    let supervisor = fixture.start().await;
    assert!(tokio::net::TcpStream::connect(proxy).await.is_err());
    let commands = vec![format!(
        r#"if [ "${{CHRONO_INSTALL_FIXTURE+set}}" = set ] || [ "${{NYXID_INSTALL_FIXTURE+set}}" = set ]; then exit 11; fi
if (exec 3<>/dev/tcp/127.0.0.1/{}) 2>/dev/null; then exit 12; fi
touch install-complete"#,
        proxy.port()
    )];
    let request = fixture.request(&supervisor, 1, bootstrap(7, commands));
    let response: BootstrapRuntimeResponse =
        receipt(&supervisor, BOOTSTRAP_RUNTIME_PATH, &request).await;
    validate_bootstrap_receipt_for_home(&request, &response, &fixture.config.home).unwrap();
    assert!(fixture.config.home.join("install-complete").is_file());
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        tokio::net::TcpStream::connect(proxy),
    )
    .await
    .unwrap()
    .unwrap();
}

#[tokio::test]
async fn old_workspace_tombstone_keeps_a_same_name_successor() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    let install = fixture.request(&supervisor, 1, bootstrap(8, vec![]));
    let _: BootstrapRuntimeResponse = receipt(&supervisor, BOOTSTRAP_RUNTIME_PATH, &install).await;
    let project = fixture.config.home.join("project");
    let marker = project.join(".git/info/cma-workspace-id");
    let replacement = std::fs::read(&marker).unwrap();
    let old = RetainedDirectoryTombstone {
        home_identity: HOME_IDENTITY.into(),
        incarnation_id: "previous-workspace".into(),
        path: project.to_str().unwrap().into(),
    };
    let mut request = fixture.request(
        &supervisor,
        2,
        RestoreAndReopenBatchPayload {
            rt_op_id: format!("{:064x}", 9),
            credential: credential(),
            pending_dir_tombstones: vec![old],
            agents: vec![],
        },
    );
    let response: RestoreAndReopenBatchResponse =
        receipt(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
    validate_reopen_batch_receipt(&request, &response).unwrap();
    assert_eq!(std::fs::read(marker).unwrap(), replacement);

    let worktree = project.join(".worktrees/wt-1");
    std::fs::create_dir_all(&worktree).unwrap();
    std::fs::write(worktree.join("visible"), b"retained").unwrap();
    request.authority_fence = 3;
    request.provenance.as_mut().unwrap().originating_fence = 3;
    request.request.rt_op_id = format!("{:064x}", 10);
    request.request.pending_dir_tombstones = vec![RetainedDirectoryTombstone {
        home_identity: HOME_IDENTITY.into(),
        incarnation_id: "wkt_domain_fixture".into(),
        path: worktree.to_str().unwrap().into(),
    }];
    let (status, body) = post(&supervisor, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
    assert!(!status.is_success());
    assert!(
        String::from_utf8_lossy(&body).contains("worktree tombstone lacks its materialization key")
    );
    assert_eq!(
        std::fs::read(worktree.join("visible")).unwrap(),
        b"retained"
    );
}
