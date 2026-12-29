use std::path::PathBuf;
use std::time::Duration;

use super::{status, Fixture, Supervisor, SupervisorBoundary};
use crate::workspace_journal::{self, Begin};
use cma_runtime_wire::workspace::{WorkspaceReceipt, WorkspaceRequest, WorkspaceSource};

impl Supervisor {
    pub(crate) async fn restart_after_writer_release(
        config: &crate::config::RuntimeConfig,
    ) -> std::sync::Arc<Self> {
        // The old Supervisor's SQLite worker releases custody on its own thread.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match Self::start(config.clone(), SupervisorBoundary::default()).await {
                    Err(error) if error.code == "mutation_ledger_writer_held" => {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    result => return result.unwrap(),
                }
            }
        })
        .await
        .expect("old SQLite worker released runtime ledger custody")
    }
}

fn request(source: WorkspaceSource) -> WorkspaceRequest {
    WorkspaceRequest::new(
        "workspace:wks_pending:prepare:v1",
        "wks_pending",
        "project",
        source,
    )
}

fn clone_request() -> WorkspaceRequest {
    request(WorkspaceSource::Clone {
        url: "https://github.com/example/project".into(),
        reference: Some("main".into()),
    })
}

fn begin_journal(
    fixture: &Fixture,
    request: &WorkspaceRequest,
) -> crate::failure::Result<Begin<WorkspaceReceipt>> {
    workspace_journal::begin(
        &fixture.config.state_root,
        &fixture.config.home,
        fixture.config.allow_local_git,
        &fixture.config.sandbox_id,
        &request.workspace_id,
        "prepare",
        &request.operation_id,
        &request.request_sha256,
        request,
    )
}

fn journal(fixture: &Fixture, request: &WorkspaceRequest) -> Begin<WorkspaceReceipt> {
    begin_journal(fixture, request).unwrap()
}

fn interrupted_clone(fixture: &Fixture) -> PathBuf {
    let staged = fixture.config.home.join(".cma/preparing/wks_pending");
    std::fs::create_dir_all(staged.join(".git/info")).unwrap();
    std::fs::write(staged.join(".git/index.lock"), b"unfinished index").unwrap();
    std::fs::write(staged.join("retained-file"), b"retained checkout contents").unwrap();
    staged
}

async fn startup(fixture: &Fixture) -> std::sync::Arc<Supervisor> {
    Supervisor::start(fixture.config.clone(), SupervisorBoundary::default())
        .await
        .unwrap()
}

async fn startup_error(fixture: &Fixture) -> crate::failure::RuntimeError {
    match Supervisor::start(fixture.config.clone(), SupervisorBoundary::default()).await {
        Ok(_) => panic!("startup accepted unresolved workspace I/O"),
        Err(error) => error,
    }
}

#[tokio::test]
async fn interrupted_clone_settles_without_losing_files_or_inventing_runtime_readiness() {
    for installed in [false, true] {
        let fixture = Fixture::new();
        let original = startup(&fixture).await;
        if installed {
            super::bootstrap_home(&original, vec![]).await;
        }
        let request = clone_request();
        assert!(matches!(journal(&fixture, &request), Begin::New(_)));
        let staged = interrupted_clone(&fixture);
        drop(original);

        // Both the first recovery and a subsequent boot must serve the actual
        // installation state while retaining the terminal workspace outcome.
        for fence in 2..=3 {
            let restarted = Supervisor::restart_after_writer_release(&fixture.config).await;
            let observed = status(restarted.dispatch(fixture.status()).await);
            assert_eq!(observed.installation_ready, installed);
            assert!(!observed.credential_ready && !observed.restore_pending);
            assert_eq!(observed.agent_processes, 0);
            let Begin::Indeterminate(error) = journal(&fixture, &request) else {
                panic!("partial clone did not retain its indeterminate outcome");
            };
            assert_eq!(error.code, "workspace_prepare_outcome_unknown");
            assert!(!error.retryable);
            assert!(!fixture.config.home.join("project").exists());
            assert!(!staged.join(".git/info/cma-workspace-id").exists());
            assert_eq!(
                std::fs::read(staged.join(".git/index.lock")).unwrap(),
                b"unfinished index"
            );
            assert_eq!(
                std::fs::read(staged.join("retained-file")).unwrap(),
                b"retained checkout contents"
            );
            if installed {
                let (status_code, body) = super::rotate(&restarted, fence).await;
                assert!(status_code.is_success(), "{body}");
                assert!(status(restarted.dispatch(fixture.status()).await).credential_ready);
            }
            // Historical prepare receipts remain readable after the v3 route
            // is retired, including after credentials are renewed on v4.
            let Begin::Indeterminate(replayed) = journal(&fixture, &request) else {
                panic!("partial clone lost its terminal receipt");
            };
            assert_eq!(replayed.code, error.code);
            assert_eq!(replayed.detail, error.detail);
            assert_eq!(replayed.retryable, error.retryable);
            let mut changed = request.clone();
            changed.name = "different-project".into();
            changed.request_sha256 = changed.computed_sha256();
            let Err(refused) = begin_journal(&fixture, &changed) else {
                panic!("historical journal accepted changed preparation input");
            };
            assert_eq!(refused.code, "workspace_replay_mismatch");
        }
    }
}

#[tokio::test]
async fn completed_staging_with_matching_identity_publishes_exact_receipt() {
    let fixture = Fixture::new();
    drop(fixture.supervisor());
    let request = request(WorkspaceSource::Init);
    assert!(matches!(journal(&fixture, &request), Begin::New(_)));
    let staging_root = fixture.config.home.join(".cma/preparing");
    let mut staged_request = request.clone();
    staged_request.name.clone_from(&request.workspace_id);
    let prepared = crate::workspace_source::prepare(&staging_root, true, &staged_request)
        .await
        .unwrap();
    std::fs::write(
        staging_root.join("wks_pending/retained-file"),
        b"completed checkout contents",
    )
    .unwrap();

    let _restarted = startup(&fixture).await;
    let Begin::Completed(receipt) = journal(&fixture, &request) else {
        panic!("completed clone did not recover its receipt");
    };
    assert_eq!(receipt.operation_id, request.operation_id);
    assert_eq!(receipt.request_sha256, request.request_sha256);
    assert_eq!(receipt.workspace_id, request.workspace_id);
    assert_eq!(receipt.name, request.name);
    assert_eq!(receipt.resolved_commit, prepared.resolved_commit);
    assert_eq!(
        receipt.path,
        fixture.config.home.join("project").to_string_lossy()
    );
    assert!(!staging_root.join("wks_pending").exists());
    assert_eq!(
        std::fs::read(fixture.config.home.join("project/retained-file")).unwrap(),
        b"completed checkout contents"
    );
    assert_eq!(
        std::fs::read(
            fixture
                .config
                .home
                .join("project/.git/info/cma-workspace-id")
        )
        .unwrap(),
        b"wks_pending"
    );
}

#[tokio::test]
async fn wrong_staged_identity_remains_a_terminal_mismatch_without_publication() {
    let fixture = Fixture::new();
    drop(fixture.supervisor());
    let request = clone_request();
    assert!(matches!(journal(&fixture, &request), Begin::New(_)));
    let staged = interrupted_clone(&fixture);
    let marker = staged.join(".git/info/cma-workspace-id");
    std::fs::write(&marker, b"wks_successor").unwrap();

    let _restarted = startup(&fixture).await;
    let Begin::Failed(error) = journal(&fixture, &request) else {
        panic!("foreign identity did not preserve its terminal mismatch");
    };
    assert_eq!(error.code, "workspace_incarnation_mismatch");
    assert!(!error.retryable);
    assert_eq!(std::fs::read(marker).unwrap(), b"wks_successor");
    assert!(staged.join("retained-file").is_file());
    assert!(!fixture.config.home.join("project").exists());
}

#[tokio::test]
async fn real_staged_identity_io_errors_leave_preparation_pending_and_block_startup() {
    for unreadable in ["marker-directory", "info-file", "dangling-marker"] {
        let fixture = Fixture::new();
        drop(fixture.supervisor());
        let request = clone_request();
        assert!(matches!(journal(&fixture, &request), Begin::New(_)));
        let staged = interrupted_clone(&fixture);
        let marker = staged.join(".git/info/cma-workspace-id");
        match unreadable {
            "marker-directory" => std::fs::create_dir(&marker).unwrap(),
            "info-file" => {
                std::fs::remove_dir(staged.join(".git/info")).unwrap();
                std::fs::write(staged.join(".git/info"), b"preserve invalid entry").unwrap();
            }
            "dangling-marker" => {
                std::os::unix::fs::symlink("absent-identity", &marker).unwrap();
            }
            _ => unreachable!(),
        }
        let error = startup_error(&fixture).await;
        assert_eq!(error.code, "workspace_io_failed", "{unreadable}");
        assert!(error.retryable, "{unreadable}");
        assert!(matches!(journal(&fixture, &request), Begin::Started(_)));
        assert!(staged.join("retained-file").is_file());
        assert!(!fixture.config.home.join("project").exists());
    }
}

#[tokio::test]
async fn missing_published_identity_does_not_gain_staging_recovery_authority() {
    let fixture = Fixture::new();
    drop(fixture.supervisor());
    let request = clone_request();
    assert!(matches!(journal(&fixture, &request), Begin::New(_)));
    let published = fixture.config.home.join("project");
    std::fs::create_dir_all(published.join(".git/info")).unwrap();
    std::fs::write(published.join("retained-file"), b"published contents").unwrap();

    let error = startup_error(&fixture).await;
    assert_eq!(error.code, "workspace_io_failed");
    assert!(error.retryable);
    assert!(matches!(journal(&fixture, &request), Begin::Started(_)));
    assert_eq!(
        std::fs::read(published.join("retained-file")).unwrap(),
        b"published contents"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn v4_workspace_supervisor_removal_joins_real_slots() {
    use cma_runtime_wire::wire::v4::*;
    use serde_json::json;
    use std::fs;
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-workspace-finality-{}", uuid::Uuid::new_v4()));
    let mut config = crate::config::RuntimeConfig::for_test(root.join("home"));
    let transfer = root.join("transfer");
    config.home_identity = Some("a".repeat(43));
    config.checkpoint_root = transfer.join("cma-checkpoints");
    config
        .process_env
        .insert("TMPDIR".into(), transfer.to_string_lossy().into_owned());
    for path in [&config.home, &config.state_root, &transfer] {
        fs::create_dir_all(path).unwrap();
    }
    let supervisor = Supervisor::start(
        config.clone(),
        crate::writer_fence::SupervisorBoundary::install().unwrap(),
    )
    .await
    .unwrap();
    *supervisor.phase.write().await = super::super::Phase::Credentialed;
    let token = "1".repeat(64);
    let auth = crate::control_auth::ControlAuth::from_token(token.clone()).unwrap();
    let router = crate::link::router(supervisor.clone()).layer(
        axum::middleware::from_fn_with_state(auth, crate::control_auth::authenticate),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = reqwest::Client::new();
    let envelope = |fence, slot: bool, payload| {
        json!({
            "authority_fence": fence, "request": payload,
            "provenance": {"originating_fence": fence, "workspace_id": slot.then_some("original"),
            "runtime": {"sandbox_id": config.sandbox_id, "generation": config.generation,
                "home_identity": config.home_identity, "boot_id": supervisor.boot_id()}}
        })
    };
    let post = async |path: &str, body: serde_json::Value| {
        client
            .post(format!("http://{address}{path}"))
            .header("x-cma-runtime-token", &token)
            .json(&body)
            .send()
            .await
            .unwrap()
    };
    let initialized: InitializeWorkspaceResponse = post(INITIALIZE_WORKSPACE_PATH, envelope(1, false, json!({
        "rt_op_id": "a".repeat(64), "workspace": {"workspace_id": "original", "name":"project", "source":{"type":"init"}, "clone_depth":1},
        "setup":{"commands":[], "timeout_s":5, "total_timeout_s":10, "output_limit":1024}
    }))).await.error_for_status().unwrap().json().await.unwrap();
    assert_eq!(initialized.receipt.workspace.workspace_id, "original");
    assert_eq!(initialized.authority_fence, 1);
    let program = r#"
        printf '%s' "$$" > "$HOME/process"
        while IFS= read -r packet; do
            case "$packet" in
                *'"method":"initialize"'*)
                    printf '{"jsonrpc":"2.0","id":"cma-runtime-initialize","result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}}\n' ;;
                *'"method":"session/new"'*)
                    mkdir -p "$HOME/sessions"
                    printf '{"payload":{"id":"conversation-1"}}\n' > "$HOME/sessions/conversation.jsonl"
                    printf '{"jsonrpc":"2.0","id":"cma-runtime-session","result":{"sessionId":"conversation-1"}}\n' ;;
            esac
        done
    "#;
    for (slot, key) in [("owned-live", "b"), ("owned-stopped", "c")] {
        let opened: OpenAgentCompleteResponse = post(OPEN_AGENT_COMPLETE_PATH, envelope(2, true, json!({
            "rt_op_id":key.repeat(64), "resources":{"agent_id":slot,"worktree":{"workspace":"project","name":slot},"base":initialized.receipt.workspace.resolved_commit},
            "launch":{"program":"/bin/sh","args":["-c",program]}
        }))).await.error_for_status().unwrap().json().await.unwrap();
        assert_eq!(opened.receipt.resources.agent_id.as_str(), slot);
    }
    let stopped_request = json!({"t":"stop_agent", "d":envelope(3,true,json!({"rt_op_id":"d".repeat(64),"slot":"owned-stopped"}))});
    let response: ControlResponse = post("/runtime/control", stopped_request)
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let ControlResponse::StopAgent(receipt) = response else {
        panic!("missing strict stop receipt")
    };
    assert_eq!(receipt.receipt.live_processes, 0);
    let bridge = supervisor.bridge("owned-live").await.unwrap();
    let pid: i32 = fs::read_to_string(config.agent_home("owned-live").join("process"))
        .unwrap()
        .parse()
        .unwrap();
    // Interrupt the setup driver after its script has produced a visible
    // effect. Retry through the real admitted route with the sibling alive.
    let interrupted: InitializeWorkspacePayload = serde_json::from_value(json!({
        "rt_op_id":"9".repeat(64), "workspace":{"workspace_id":"interrupted","name":"interrupted-project","source":{"type":"init"},"clone_depth":1},
        "setup":{"commands":["printf 'once\\n' >> \"$HOME/setup-executions\"; printf '%s' \"$$\" > \"$HOME/setup-process\"; sleep 60 & child=$!; printf '%s' \"$child\" > \"$HOME/setup-child\"; wait \"$child\""],"timeout_s":120,"total_timeout_s":120,"output_limit":1024}
    })).unwrap();
    let interrupted_config = config.clone();
    let interrupted_payload = interrupted.clone();
    let task = tokio::spawn(async move {
        let config = &interrupted_config;
        let request = &interrupted_payload;
        crate::workspace_source::staging::prepare_with(config, request, |cwd| async move {
            crate::command::run_workspace_setup(config, &request.rt_op_id, &cwd, &request.setup)
                .await
        })
        .await
    });
    let executions = config.home.join("setup-executions");
    let setup_process = config.home.join("setup-process");
    let setup_child = config.home.join("setup-child");
    tokio::time::timeout(Duration::from_secs(10), async {
        while !executions.exists() || !setup_process.exists() || !setup_child.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let setup_pid: i32 = fs::read_to_string(setup_process).unwrap().parse().unwrap();
    let child_pid: i32 = fs::read_to_string(setup_child).unwrap().parse().unwrap();
    task.abort();
    assert!(task.await.err().is_some_and(|error| error.is_cancelled()));
    let retry = post(
        INITIALIZE_WORKSPACE_PATH,
        envelope(4, false, serde_json::to_value(&interrupted).unwrap()),
    )
    .await;
    let status = retry.status();
    assert!(!status.is_success());
    let failure: serde_json::Value = retry.json().await.unwrap();
    assert_eq!(failure["code"], "workspace_initialize_discarded");
    assert!(
        failure
            .to_string()
            .contains("workspace_setup_indeterminate"),
        "{failure}"
    );
    let replay = post(
        INITIALIZE_WORKSPACE_PATH,
        envelope(4, false, serde_json::to_value(&interrupted).unwrap()),
    )
    .await;
    assert_eq!(replay.status(), status);
    assert_eq!(replay.json::<serde_json::Value>().await.unwrap(), failure);
    assert_eq!(fs::read(executions).unwrap(), b"once\n");
    assert_ne!(unsafe { libc::kill(setup_pid, 0) }, 0);
    assert_ne!(unsafe { libc::kill(child_pid, 0) }, 0);
    assert!(!config.home.join("interrupted-project").exists());
    assert!(!config
        .home
        .join(".cma/staging")
        .join(&interrupted.rt_op_id)
        .join("checkout/interrupted-project")
        .exists());
    assert!(!bridge.is_ended());
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    let remove = |key: &str, fence, slots| {
        envelope(
            fence,
            false,
            json!({"rt_op_id":key.repeat(64),"workspace_id":"original","name":"project","agent_slots":slots}),
        )
    };
    let invalid = post(
        REMOVE_WORKSPACE_PATH,
        remove("e", 4, vec!["owned-live", "owned-stopped", "unknown"]),
    )
    .await;
    assert_eq!(invalid.status(), reqwest::StatusCode::BAD_REQUEST);
    assert_eq!(
        invalid.json::<serde_json::Value>().await.unwrap()["code"],
        "workspace_removal_lineage_changed"
    );
    assert!(!bridge.is_ended());
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    assert!(config.home.join("project").is_dir());
    let gate = super::super::workspace_effects::pause_at_stop(
        &config.home,
        cma_runtime_wire::agent::AgentSlot::new("owned-live"),
    );
    let removal = post(
        REMOVE_WORKSPACE_PATH,
        remove("f", 5, vec!["owned-live", "owned-stopped"]),
    );
    tokio::pin!(removal);
    tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(5), gate.entered.notified()) => result.unwrap(),
        response = &mut removal => panic!("removal returned before strict Stop: {}", response.status()),
    }
    assert!(!bridge.is_ended());
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    assert!(config.home.join("project").is_dir());
    gate.release.notify_one();
    let receipt: RemoveWorkspaceResponse = removal
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(receipt.authority_fence, 5);
    assert_eq!(receipt.receipt.rt_op_id, "f".repeat(64));
    assert_eq!(receipt.receipt.workspace_id, "original");
    assert!(bridge.is_ended());
    assert!(supervisor.bridge("owned-live").await.is_none());
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0);
    assert!(!config.home.join("project").exists());
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
    drop(supervisor);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn list_recovers_a_pending_workspace_before_exposing_the_home() {
    use cma_runtime_wire::agent_filesystem::AgentFileListRequest;
    use cma_runtime_wire::wire::{RequestFrame, ResponseFrame};

    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    super::bootstrap_home(&supervisor, vec![]).await;
    let pending = request(WorkspaceSource::Init);
    assert!(matches!(journal(&fixture, &pending), Begin::New(_)));
    let listing = RequestFrame::ListAgentFiles(AgentFileListRequest {
        owner_access: true,
        protected_paths: Vec::new(),
        sandbox_id: fixture.config.sandbox_id.clone(),
        runtime_generation: fixture.config.generation,
        boot_id: supervisor.boot_id().into(),
        path: String::new(),
    });
    let shared = supervisor.operation_gate.read().await;
    let result = supervisor.dispatch(listing);
    tokio::pin!(result);
    assert!(futures_util::poll!(&mut result).is_pending());
    assert!(!fixture.config.home.join("project").exists());
    drop(shared);
    let ResponseFrame::ListAgentFiles(receipt) = result.await else {
        panic!("pending Workspace recovery must precede listing");
    };
    assert!(receipt.entries.iter().any(|entry| entry.name == "project"));
    assert!(matches!(journal(&fixture, &pending), Begin::Completed(_)));
}
