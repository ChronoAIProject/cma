use axum::{
    body::{to_bytes, Body, Bytes},
    http::{Request, StatusCode},
    Router,
};
#[cfg(target_os = "linux")]
use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::wire::v4::{
    BootstrapRuntimeResponse, InitializeWorkspaceResponse, PublishedWorkspace,
    RemoveWorkspaceResponse, BOOTSTRAP_RUNTIME_PATH, INITIALIZE_WORKSPACE_PATH,
    REMOVE_WORKSPACE_PATH,
};
#[cfg(target_os = "linux")]
use cma_runtime_wire::wire::v4::{
    ControlResponse, OpenAgentCompleteResponse, OPEN_AGENT_COMPLETE_PATH,
};
#[cfg(target_os = "linux")]
use cma_runtime_wire::workspace::{WorkspaceRemoveReceipt, WorkspaceRemoveRequest};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tower::ServiceExt as _;

use crate::config::RuntimeConfig;
use crate::supervisor::Supervisor;
#[cfg(target_os = "linux")]
use crate::workspace_journal::{self, Begin as WorkspaceBegin};
use crate::writer_fence::SupervisorBoundary;

#[cfg(target_os = "linux")]
fn remove_journal(config: &RuntimeConfig) -> WorkspaceBegin<WorkspaceRemoveReceipt> {
    let request =
        WorkspaceRemoveRequest::new("workspace:target_id:remove:v1", "target_id", "target");
    workspace_journal::begin(
        &config.state_root,
        &config.home,
        config.allow_local_git,
        &config.sandbox_id,
        &request.workspace_id,
        "remove",
        &request.operation_id,
        &request.request_sha256,
        &request,
    )
    .unwrap()
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn workspace_remove_keeps_gate_from_idle_check_through_queued_open() {
    let fixture = WorkspaceFixture::new("remove-open-race", SupervisorBoundary::default()).await;
    fixture.bootstrap().await;
    let target = fixture.initialize(2, 'b', "target_id", "target").await;
    let sibling = fixture.initialize(2, 'c', "sibling_id", "sibling").await;
    fixture.open(3, 'd', &sibling, "agent-sibling").await;

    // The v4 request retains the operation gate while its inventory read waits.
    let inventory = fixture.supervisor().agents.write().await;
    let mut remove = Box::pin(fixture.post(REMOVE_WORKSPACE_PATH, fixture.removal(4, 'e', &[])));
    fixture.wait_for_removal_gate(remove.as_mut()).await;

    let mut queued_open = Box::pin(fixture.post(
        OPEN_AGENT_COMPLETE_PATH,
        fixture.open_request(4, 'f', &target, "agent-target"),
    ));
    assert!(futures_util::poll!(queued_open.as_mut()).is_pending());
    drop(inventory);
    let ((removed, receipt), (opened, refusal)) =
        tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(remove, queued_open)
        })
        .await
        .unwrap();
    assert_eq!(
        removed,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&receipt)
    );
    assert_eq!(opened, StatusCode::BAD_REQUEST);
    assert_eq!(error_code(&refusal), "runtime_mutation_parent_superseded");
    assert!(!fixture.config.home.join("target").exists());
    assert!(fixture.supervisor().bridge("agent-target").await.is_none());
    fixture.live_sentinel("agent-sibling").await;
    fixture.stop(5, '8', &sibling, "agent-sibling").await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn workspace_remove_recovery_preserves_open_agents_until_exact_close() {
    for restart in [false, true] {
        let mut fixture =
            WorkspaceFixture::new("historical-removal", SupervisorBoundary::default()).await;
        fixture.bootstrap().await;
        let target = fixture.initialize(2, 'b', "target_id", "target").await;
        let sibling = fixture.initialize(2, 'c', "sibling_id", "sibling").await;
        fixture.open(3, 'd', &target, "agent-target").await;
        fixture.open(3, 'e', &sibling, "agent-sibling").await;
        assert!(matches!(
            remove_journal(&fixture.config),
            WorkspaceBegin::New(_)
        ));
        let sibling_sentinel = fixture.live_sentinel("agent-sibling").await;
        let target_sentinel = fixture.live_sentinel("agent-target").await;
        let sibling_worktree =
            crate::worktree::expected_path(&fixture.config.home, "sibling", "agent-sibling");
        let target_worktree =
            crate::worktree::expected_path(&fixture.config.home, "target", "agent-target");

        if restart {
            // Simulate process loss with no durable Stop receipt.
            let bridges = fixture
                .supervisor()
                .agents
                .read()
                .await
                .values()
                .map(|process| Arc::clone(&process.bridge))
                .collect::<Vec<_>>();
            for bridge in bridges {
                bridge.terminate().await.unwrap();
            }
            fixture.restart().await;
            assert!(fixture.supervisor().agents.read().await.is_empty());
        } else {
            fixture.supervisor().recover_journals().await.unwrap();
        }
        assert!(matches!(
            remove_journal(&fixture.config),
            WorkspaceBegin::Started(_)
        ));
        assert_eq!(std::fs::read(target_sentinel).unwrap(), b"writer alive");
        assert!(target_worktree.is_dir());
        assert!(fixture
            .supervisor()
            .ensure_historical_workspace_removal_idle("target_id", "target")
            .await
            .is_err());

        fixture.stop(4, 'f', &target, "agent-target").await;
        fixture.supervisor().recover_journals().await.unwrap();
        assert!(!fixture.config.home.join("target").exists());
        let WorkspaceBegin::Completed(receipt) = remove_journal(&fixture.config) else {
            panic!("recovery did not complete the original historical removal");
        };
        let request =
            WorkspaceRemoveRequest::new("workspace:target_id:remove:v1", "target_id", "target");
        assert_eq!(receipt.operation_id, request.operation_id);
        assert_eq!(receipt.request_sha256, request.request_sha256);
        assert_eq!(receipt.workspace_id, request.workspace_id);
        assert_eq!(std::fs::read(sibling_sentinel).unwrap(), b"writer alive");
        assert!(sibling_worktree.is_dir());
        assert!(fixture
            .supervisor()
            .ensure_historical_workspace_removal_idle("sibling_id", "sibling")
            .await
            .is_err());
        if !restart {
            fixture.live_sentinel("agent-sibling").await;
        }
        fixture.stop(5, '9', &sibling, "agent-sibling").await;
    }
}

#[tokio::test]
async fn detached_workspace_remove_retains_transferred_gate_after_caller_cancellation() {
    let fixture = WorkspaceFixture::new("remove-disconnect", SupervisorBoundary::default()).await;
    fixture.bootstrap().await;
    fixture.initialize(2, 'b', "target_id", "target").await;
    let inventory = fixture.supervisor().agents.write().await;
    let request = fixture.removal(3, 'c', &[]);
    let mut removal = Box::pin(fixture.post(REMOVE_WORKSPACE_PATH, request.clone()));
    fixture.wait_for_removal_gate(removal.as_mut()).await;
    drop(removal);
    assert!(fixture.supervisor().operation_gate.try_write().is_err());
    assert!(fixture.config.home.join("target").exists());
    drop(inventory);
    let guard = tokio::time::timeout(
        Duration::from_secs(3),
        fixture.supervisor().operation_gate.write(),
    )
    .await
    .unwrap();
    assert!(!fixture.config.home.join("target").exists());
    drop(guard);
    let receipt: RemoveWorkspaceResponse = fixture.receipt(REMOVE_WORKSPACE_PATH, request).await;
    assert_eq!(receipt.authority_fence, 3);
    assert_eq!(receipt.receipt.rt_op_id, "c".repeat(64));
    assert_eq!(receipt.receipt.workspace_id, "target_id");
}

pub(super) struct WorkspaceFixture {
    root: PathBuf,
    pub(super) config: RuntimeConfig,
    supervisor: Option<Arc<Supervisor>>,
}

impl WorkspaceFixture {
    pub(super) async fn new(name: &str, boundary: SupervisorBoundary) -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("workspace-{name}-{}", uuid::Uuid::new_v4()));
        let mut config = RuntimeConfig::for_test(root.join("home"));
        let transfer = root.join("transfer");
        config.home_identity = Some("a".repeat(43));
        config.checkpoint_root = transfer.join("cma-checkpoints");
        config
            .process_env
            .insert("TMPDIR".into(), transfer.to_str().unwrap().into());
        for path in [&config.home, &config.state_root, &transfer] {
            std::fs::create_dir_all(path).unwrap();
        }
        let supervisor = Supervisor::start(config.clone(), boundary).await.unwrap();
        Self {
            root,
            config,
            supervisor: Some(supervisor),
        }
    }

    pub(super) fn supervisor(&self) -> &Supervisor {
        self.supervisor.as_deref().unwrap()
    }

    pub(super) async fn restart(&mut self) {
        drop(self.supervisor.take());
        let supervisor = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match Supervisor::start(self.config.clone(), SupervisorBoundary::default()).await {
                    Err(error) if error.code == "mutation_ledger_writer_held" => {
                        // The old ledger worker may still be releasing its file lock.
                        tokio::time::sleep(Duration::from_millis(2)).await;
                    }
                    result => break result.unwrap(),
                }
            }
        })
        .await
        .expect("dropped runtime must release its retained ledger");
        self.supervisor = Some(supervisor);
    }

    #[cfg(target_os = "linux")]
    pub(super) async fn replace_without_old_journal(&mut self) {
        drop(self.supervisor.take());
        std::fs::remove_dir_all(&self.config.home).unwrap();
        self.config.generation += 1;
        self.config.state_root = self.root.join("replacement-state");
        let transfer = self.root.join("replacement-transfer");
        self.config.checkpoint_root = transfer.join("cma-checkpoints");
        self.config
            .process_env
            .insert("TMPDIR".into(), transfer.to_str().unwrap().into());
        for path in [&self.config.home, &self.config.state_root, &transfer] {
            std::fs::create_dir_all(path).unwrap();
        }
        self.restart().await;
    }

    pub(super) fn request(&self, fence: u64, workspace_id: Option<&str>, request: Value) -> Value {
        json!({
            "authority_fence": fence, "request": request,
            "provenance": {"originating_fence": fence, "workspace_id": workspace_id,
                "runtime": {"sandbox_id": self.config.sandbox_id, "generation": self.config.generation,
                    "home_identity": self.config.home_identity, "boot_id": self.supervisor().boot_id()}}
        })
    }

    pub(super) async fn post(&self, route: &str, body: Value) -> (StatusCode, Bytes) {
        let response = workspace_router(self.supervisor.as_ref().unwrap().clone())
            .oneshot(
                Request::post(route)
                    .header("content-type", "application/json")
                    .header("x-cma-runtime-token", "1".repeat(64))
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        (status, body)
    }

    async fn wait_for_removal_gate<F: std::future::Future>(
        &self,
        operation: std::pin::Pin<&mut F>,
    ) {
        tokio::select! {
            _ = operation => panic!("removal finished while its inventory was held"),
            result = tokio::time::timeout(Duration::from_secs(3), async {
                while self.supervisor().operation_gate.try_write().is_ok() {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            }) => result.expect("removal must acquire the operation gate"),
        }
    }

    pub(super) async fn receipt<T: serde::de::DeserializeOwned>(
        &self,
        route: &str,
        body: Value,
    ) -> T {
        let (status, body) = self.post(route, body).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{route}: {}",
            String::from_utf8_lossy(&body)
        );
        serde_json::from_slice(&body).unwrap()
    }

    pub(super) async fn bootstrap(&self) {
        let receipt: BootstrapRuntimeResponse = self.receipt(
            BOOTSTRAP_RUNTIME_PATH,
            self.request(1, None, json!({
                "rt_op_id": "a".repeat(64), "credential": {"value":"fixture-only","custody_generation":1},
                "install": empty_commands(), "default_workspace": workspace("default_id", "default-project")
            })),
        ).await;
        assert_eq!(receipt.authority_fence, 1);
        assert_eq!(receipt.receipt.default_workspace.workspace_id, "default_id");
    }

    pub(super) async fn initialize(
        &self,
        fence: u64,
        key: char,
        id: &str,
        name: &str,
    ) -> PublishedWorkspace {
        let receipt: InitializeWorkspaceResponse = self
            .receipt(
                INITIALIZE_WORKSPACE_PATH,
                self.initialize_request(fence, key, id, name),
            )
            .await;
        assert_eq!(receipt.authority_fence, fence);
        assert_eq!(receipt.receipt.workspace.workspace_id, id);
        receipt.receipt.workspace
    }

    pub(super) fn initialize_request(&self, fence: u64, key: char, id: &str, name: &str) -> Value {
        self.request(fence, None, json!({
            "rt_op_id": key.to_string().repeat(64), "workspace":workspace(id, name), "setup":empty_commands()
        }))
    }

    #[cfg(target_os = "linux")]
    pub(super) fn open_request(
        &self,
        fence: u64,
        key: char,
        workspace: &PublishedWorkspace,
        slot: &str,
    ) -> Value {
        let worktree = crate::worktree::expected_path(&self.config.home, &workspace.name, slot);
        let program = r#"
            while IFS= read -r packet; do
                case "$packet" in
                    *'"method":"initialize"'*)
                        printf '{"jsonrpc":"2.0","id":"cma-runtime-initialize","result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}}\n' ;;
                    *'"method":"session/new"'*)
                        printf 'writer alive' > "$1/sentinel" || exit 1
                        mkdir -p "$HOME/sessions"
                        printf '{"payload":{"id":"conversation-worker"}}\n' > "$HOME/sessions/conversation.jsonl"
                        printf '{"jsonrpc":"2.0","id":"cma-runtime-session","result":{"sessionId":"conversation-worker"}}\n' ;;
                esac
            done
        "#;
        self.request(
            fence,
            Some(&workspace.workspace_id),
            json!({
                "rt_op_id":key.to_string().repeat(64),
                "resources":{"agent_id":slot,"worktree":{"workspace":workspace.name,"name":slot},
                    "base":workspace.resolved_commit},
                "launch":{"program":"/bin/sh","args":["-c",program,"writer",worktree]}
            }),
        )
    }

    #[cfg(target_os = "linux")]
    pub(super) async fn open(
        &self,
        fence: u64,
        key: char,
        workspace: &PublishedWorkspace,
        slot: &str,
    ) {
        let receipt: OpenAgentCompleteResponse = self
            .receipt(
                OPEN_AGENT_COMPLETE_PATH,
                self.open_request(fence, key, workspace, slot),
            )
            .await;
        assert_eq!(receipt.authority_fence, fence);
        assert_eq!(receipt.receipt.resources.agent_id.as_str(), slot);
    }

    pub(super) fn removal(&self, fence: u64, key: char, slots: &[&str]) -> Value {
        self.request(fence, None, json!({
            "rt_op_id":key.to_string().repeat(64), "workspace_id":"target_id","name":"target","agent_slots":slots
        }))
    }

    #[cfg(target_os = "linux")]
    pub(super) async fn stop(
        &self,
        fence: u64,
        key: char,
        workspace: &PublishedWorkspace,
        slot: &str,
    ) {
        let stopped: ControlResponse = self.receipt(
            "/runtime/control",
            json!({"t":"stop_agent","d":self.request(fence, Some(&workspace.workspace_id), json!({
                "rt_op_id":key.to_string().repeat(64),"slot":slot
            }))}),
        ).await;
        assert!(
            matches!(stopped, ControlResponse::StopAgent(receipt) if receipt.receipt.live_processes == 0)
        );
    }

    /// The fixture writes to the published worktree at session startup, even
    /// when the process was launched in its home during staging.
    #[cfg(target_os = "linux")]
    async fn live_sentinel(&self, slot: &str) -> PathBuf {
        let agents = self.supervisor().agents.read().await;
        let process = agents.get(&AgentSlot::new(slot)).unwrap();
        assert!(!process.bridge.is_ended());
        assert!(std::path::Path::new(&process.launch.cwd).is_dir());
        let sentinel = PathBuf::from(&process.launch.cwd).join("sentinel");
        assert_eq!(std::fs::read(&sentinel).unwrap(), b"writer alive");
        sentinel
    }
}

fn workspace_router(supervisor: Arc<Supervisor>) -> Router {
    let auth = crate::control_auth::ControlAuth::from_token("1".repeat(64)).unwrap();
    crate::runtime_router(supervisor, Some(auth))
}

impl Drop for WorkspaceFixture {
    fn drop(&mut self) {
        drop(self.supervisor.take());
        if let Err(error) = std::fs::remove_dir_all(&self.root) {
            eprintln!("could not clean workspace fixture: {error}");
        }
    }
}

pub(super) fn error_code(body: &[u8]) -> String {
    serde_json::from_slice::<Value>(body).unwrap()["code"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn workspace(id: &str, name: &str) -> Value {
    json!({"workspace_id":id,"name":name,"source":{"type":"init"},"clone_depth":1})
}

fn empty_commands() -> Value {
    json!({"commands": [], "timeout_s": 5, "total_timeout_s": 10, "output_limit": 1024})
}

#[cfg(target_os = "linux")]
pub(super) async fn exercise_linux_writer_boundary() {
    let boundary = SupervisorBoundary::install().unwrap();
    assert!(boundary.root.is_some());
    let fixture = WorkspaceFixture::new("real-writers", boundary).await;
    fixture.bootstrap().await;
    let target = fixture.initialize(2, 'b', "target_id", "target").await;
    let sibling = fixture.initialize(2, '9', "sibling_id", "sibling").await;
    fixture.open(3, 'c', &target, "agent-target").await;
    fixture.open(3, 'd', &sibling, "agent-sibling").await;
    let target_sentinel = fixture.live_sentinel("agent-target").await;
    let sibling_sentinel = fixture.live_sentinel("agent-sibling").await;
    let target_worktree =
        crate::worktree::expected_path(&fixture.config.home, "target", "agent-target");
    let sibling_worktree =
        crate::worktree::expected_path(&fixture.config.home, "sibling", "agent-sibling");
    let (target_pid, sibling_pid) = {
        let agents = fixture.supervisor().agents.read().await;
        let pid = |slot| {
            agents[&AgentSlot::new(slot)]
                .bridge
                .writer_session_root()
                .unwrap()
        };
        (pid("agent-target"), pid("agent-sibling"))
    };
    let request = fixture.removal(4, 'e', &["agent-target"]);
    let receipt: RemoveWorkspaceResponse = fixture
        .receipt(REMOVE_WORKSPACE_PATH, request.clone())
        .await;
    assert_eq!(receipt.authority_fence, 4);
    assert_eq!(receipt.receipt.rt_op_id, "e".repeat(64));
    assert_eq!(receipt.receipt.workspace_id, "target_id");
    assert!(!fixture.config.home.join("target").exists());
    // The Agent home is outside the workspace; removal deletes the target worktree.
    assert!(!target_worktree.exists());
    assert!(!target_sentinel.exists());
    assert!(fixture.supervisor().bridge("agent-target").await.is_none());
    let replay: RemoveWorkspaceResponse = fixture.receipt(REMOVE_WORKSPACE_PATH, request).await;
    assert_eq!(replay, receipt);
    assert_eq!(std::fs::read(sibling_sentinel).unwrap(), b"writer alive");
    assert!(sibling_worktree.is_dir());
    fixture.live_sentinel("agent-sibling").await;
    let table = crate::writer_process::process_table().unwrap();
    assert!(!table.contains_key(&target_pid));
    assert!(table.contains_key(&sibling_pid));
    assert!(!matches!(table[&sibling_pid].state, 'T' | 't' | 'Z'));
    fixture.stop(5, 'f', &sibling, "agent-sibling").await;
}
