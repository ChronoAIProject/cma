use std::{net::SocketAddr, path::PathBuf, sync::Arc};

use axum::http::StatusCode;
use layer3_adapter::{owner_protocol::*, wire::v4::*, AgentSlot};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};

use crate::{config::RuntimeConfig, supervisor::Supervisor, writer_fence::SupervisorBoundary};

const SLOT: &str = "agent-1";
const WORKSPACE: &str = "workspace-1";
const HOME: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PURGE: &str = "/runtime/agents/agent-1/purge";

struct Fixture {
    root: PathBuf,
    address: SocketAddr,
    client: reqwest::Client,
    token: String,
    runtime: RuntimeIdentity,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Fixture {
    async fn new() -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("cma-v4-ingress-{}", uuid::Uuid::new_v4()));
        let mut fixture = Self {
            root,
            address: "127.0.0.1:0".parse().unwrap(),
            client: reqwest::Client::new(),
            token: "1".repeat(64),
            runtime: RuntimeIdentity {
                sandbox_id: "sandbox-test".into(),
                generation: 1,
                home_identity: HOME.into(),
                boot_id: String::new(),
            },
            task: None,
        };
        fixture.start().await;
        fixture
    }

    async fn start(&mut self) {
        let transfer = self.root.join("transfer");
        let mut config = RuntimeConfig::for_test(self.root.join("home"));
        config.home_identity = Some(HOME.into());
        config.checkpoint_root = transfer.join("cma-checkpoints");
        config
            .process_env
            .insert("TMPDIR".into(), transfer.to_str().unwrap().into());
        for path in [&config.home, &config.state_root, &transfer] {
            std::fs::create_dir_all(path).unwrap();
        }
        let supervisor = Supervisor::start(config, SupervisorBoundary::default())
            .await
            .unwrap();
        self.runtime.boot_id = supervisor.boot_id().into();
        let auth = crate::control_auth::ControlAuth::from_token(self.token.clone()).unwrap();
        let router = super::router(supervisor).layer(axum::middleware::from_fn_with_state(
            auth,
            crate::control_auth::authenticate,
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        self.address = listener.local_addr().unwrap();
        self.task = Some(tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        }));
    }

    async fn restart(&mut self) {
        let task = self.task.take().unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        self.start().await;
    }

    fn envelope(&self, fence: u64, origin: u64, slot: bool, request: Value) -> Value {
        json!({
            "authority_fence": fence,
            "request": request,
            "provenance": {
                "originating_fence": origin,
                "workspace_id": slot.then_some(WORKSPACE),
                "runtime": self.runtime
            }
        })
    }

    async fn post(
        &self,
        path: &str,
        body: &impl Serialize,
        owner: Option<&TransportOwner>,
    ) -> reqwest::Response {
        let request = self
            .client
            .post(format!("http://{}{path}", self.address))
            .header("x-cma-runtime-token", &self.token)
            .json(body);
        match owner {
            Some(owner) => request.header(OWNER_HEADER, owner.header().unwrap()),
            None => request,
        }
        .send()
        .await
        .unwrap()
    }

    async fn receipt<T: DeserializeOwned>(
        &self,
        path: &str,
        request: &Value,
        owner: Option<&TransportOwner>,
    ) -> T {
        let response = self.post(path, request, owner).await;
        let status = response.status();
        let bytes = response.bytes().await.unwrap();
        assert_eq!(
            status,
            StatusCode::OK,
            "{path}: {}",
            String::from_utf8_lossy(&bytes)
        );
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn confirm(&self, owner: &TransportOwner) {
        let base = format!("/runtime/agents/{SLOT}/manager-ownership");
        let challenge = self.post(&format!("{base}/challenge"), owner, None).await;
        assert_eq!(challenge.status(), StatusCode::OK);
        let challenge: OwnerChallenge = challenge.json().await.unwrap();
        let response = self
            .post(
                &format!("{base}/confirm"),
                &OwnerConfirmation {
                    owner: owner.clone(),
                    nonce: challenge.nonce,
                },
                None,
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.json::<OwnerAcknowledgement>().await.unwrap().owner,
            *owner
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if let Err(error) = std::fs::remove_dir_all(&self.root) {
            eprintln!("could not clean runtime HTTP fixture: {error}");
        }
    }
}

fn id(n: u64) -> String {
    format!("{n:064x}")
}

fn commands() -> Value {
    json!({"commands": [], "timeout_s": 5, "total_timeout_s": 10, "output_limit": 1024})
}

fn workspace() -> Value {
    json!({"workspace_id": WORKSPACE, "name": "project", "source": {"type":"init"}, "clone_depth": 1})
}

fn credential() -> Value {
    json!({"value": "fixture-only", "custody_generation": 1})
}

fn purge_request(fixture: &Fixture, fence: u64, origin: u64) -> Value {
    fixture.envelope(
        fence,
        origin,
        true,
        json!({"rt_op_id": id(origin), "slot": SLOT}),
    )
}

fn owner(epoch: u64) -> TransportOwner {
    TransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        agent_id: SLOT.into(),
        instance_id: format!("test-instance-{epoch}"),
        epoch,
    }
}

async fn failure(response: reqwest::Response, status: StatusCode, code: &str) {
    assert_eq!(response.status(), status);
    assert_eq!(response.json::<Value>().await.unwrap()["code"], code);
}

#[tokio::test]
async fn v4_contract_routes_round_trip() {
    let fixture = Fixture::new().await;
    let bootstrap = fixture.envelope(
        1,
        1,
        false,
        json!({
            "rt_op_id": id(10), "credential": credential(), "install": commands(),
            "default_workspace": {
                "workspace_id": "default-workspace", "name": "default-project",
                "source": {"type":"init"}, "clone_depth": 1
            }
        }),
    );
    let reply: BootstrapRuntimeResponse = fixture
        .receipt(BOOTSTRAP_RUNTIME_PATH, &bootstrap, None)
        .await;
    assert_eq!(reply.authority_fence, 1);
    assert_eq!(reply.receipt.rt_op_id, id(10));
    assert!(fixture.root.join("home/default-project").is_dir());

    let initialize = fixture.envelope(
        1,
        1,
        false,
        json!({
            "rt_op_id": id(11), "workspace": workspace(), "setup": commands()
        }),
    );
    let initialized: InitializeWorkspaceResponse = fixture
        .receipt(INITIALIZE_WORKSPACE_PATH, &initialize, None)
        .await;
    assert_eq!(initialized.receipt.workspace.workspace_id, WORKSPACE);

    let launch = json!({
        "program": "/bin/sh", "args": ["-c", r#"
while IFS= read -r request; do
    case "$request" in
        *session/new*) result='{"sessionId":"test-conversation"}' ;;
        *session/load*) result='{}' ;;
        *) result='{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    esac
    id=$(printf '%s\n' "$request" | sed -n 's/.*"id":[[:space:]]*\("[^"]*"\|[0-9][0-9]*\).*/\1/p')
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#]
    });
    let open = fixture.envelope(
        1,
        1,
        true,
        json!({
            "rt_op_id": id(12),
            "resources": {
                "agent_id": SLOT, "worktree": {"workspace": "project", "name": SLOT},
                "base": initialized.receipt.workspace.resolved_commit
            },
            "launch": launch
        }),
    );
    let opened: OpenAgentCompleteResponse =
        fixture.receipt(OPEN_AGENT_COMPLETE_PATH, &open, None).await;
    assert_eq!(opened.receipt.resources.agent_id.as_str(), SLOT);
    assert_eq!(
        opened.receipt.conversation_id.0.as_ref() as &str,
        "test-conversation"
    );

    let mismatched = fixture.envelope(
        2,
        2,
        true,
        json!({"rt_op_id": id(13), "slot": "other-slot"}),
    );
    failure(
        fixture.post(PURGE, &mismatched, None).await,
        StatusCode::BAD_REQUEST,
        "runtime_slot_mismatch",
    )
    .await;
    assert!(std::path::Path::new(&opened.receipt.resources.home).is_dir());
    let purge = purge_request(&fixture, 2, 2);
    let purged: PurgeAgentSlotResponse = fixture.receipt(PURGE, &purge, None).await;
    assert_eq!(purged.receipt.slot.as_str(), SLOT);
    assert!(!std::path::Path::new(&opened.receipt.resources.home).exists());

    let remove = fixture.envelope(
        2,
        2,
        false,
        json!({
            "rt_op_id": id(14), "workspace_id": WORKSPACE, "name": "project", "agent_slots": []
        }),
    );
    let removed: RemoveWorkspaceResponse =
        fixture.receipt(REMOVE_WORKSPACE_PATH, &remove, None).await;
    assert_eq!(removed.receipt.workspace_id, WORKSPACE);
    assert!(!fixture.root.join("home/project").exists());

    let batch = fixture.envelope(2, 2, false, json!({
        "rt_op_id": id(15), "credential": credential(), "pending_dir_tombstones": [], "agents": []
    }));
    let reopened: RestoreAndReopenBatchResponse = fixture
        .receipt(RESTORE_AND_REOPEN_BATCH_PATH, &batch, None)
        .await;
    assert_eq!(reopened.receipt.rt_op_id, id(15));
    assert!(reopened.receipt.agents.is_empty());
}

#[tokio::test]
async fn v4_replay_checks_fence_before_cached_receipt() {
    let fixture = Fixture::new().await;
    let first = purge_request(&fixture, 1, 1);
    let saved: PurgeAgentSlotResponse = fixture.receipt(PURGE, &first, None).await;
    let next = purge_request(&fixture, 2, 2);
    let _: PurgeAgentSlotResponse = fixture.receipt(PURGE, &next, None).await;
    let stale = fixture.post(PURGE, &first, None).await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert_eq!(
        stale.json::<Value>().await.unwrap(),
        json!({"code": "stale_fence", "current_fence": 2})
    );

    let replay: PurgeAgentSlotResponse = fixture
        .receipt(PURGE, &purge_request(&fixture, 3, 1), None)
        .await;
    assert_eq!(replay.authority_fence, 3);
    assert_eq!(replay.receipt, saved.receipt);

    let mut changed = purge_request(&fixture, 3, 1);
    changed["request"]["worktree"] = json!({"workspace":"project", "name":"changed"});
    failure(
        fixture.post(PURGE, &changed, None).await,
        StatusCode::BAD_REQUEST,
        "runtime_mutation_replay_mismatch",
    )
    .await;
}

#[tokio::test]
async fn ownership_takeover_rejects_stale_cached_replay() {
    let mut fixture = Fixture::new().await;
    let prior = owner(1);
    fixture.confirm(&prior).await;
    let first = purge_request(&fixture, 1, 1);
    let saved: PurgeAgentSlotResponse = fixture.receipt(PURGE, &first, Some(&prior)).await;
    let current = owner(2);
    fixture.confirm(&current).await;

    let replay = purge_request(&fixture, 2, 1);
    failure(
        fixture.post(PURGE, &replay, Some(&prior)).await,
        StatusCode::BAD_REQUEST,
        "manager_ownership_stale",
    )
    .await;
    let confirmed: PurgeAgentSlotResponse = fixture.receipt(PURGE, &replay, Some(&current)).await;
    assert_eq!(confirmed.receipt, saved.receipt);
    assert_eq!(confirmed.authority_fence, 2);

    fixture.restart().await;
    failure(
        fixture.post(PURGE, &replay, Some(&current)).await,
        StatusCode::BAD_REQUEST,
        "runtime_mutation_identity",
    )
    .await;
    let pinned = purge_request(&fixture, 2, 1);
    failure(
        fixture.post(PURGE, &pinned, Some(&current)).await,
        StatusCode::BAD_REQUEST,
        "manager_ownership_stale",
    )
    .await;
    fixture.confirm(&current).await;
    let confirmed: PurgeAgentSlotResponse = fixture.receipt(PURGE, &pinned, Some(&current)).await;
    assert_eq!(confirmed.receipt, saved.receipt);
    let stale = fixture
        .post(PURGE, &purge_request(&fixture, 1, 1), Some(&current))
        .await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn v4_legacy_mutation_tags_are_refused_without_effects() {
    let fixture = Fixture::new().await;
    for tag in [
        "install",
        "credential",
        "credential_for_receiver",
        "bootstrap_restore",
        "prepare_workspace",
        "recover_workspace_prepare",
        "workspace_setup",
        "workspace_removal_support",
        "reconcile_workspace_removal",
        "remove_workspace",
        "prepare_agent_resources",
        "add_worktree",
        "remove_worktree",
        "materialize_agent_home",
        "install_agent_skill",
        "remove_agent_home",
        "open_agent",
        "close_agent",
        "close_confirmed_agent_open",
        "prove_agent_process_closed",
        "fence_agent_restart",
        "capture_agent",
        "checkpoint",
        "checkpoint_for_teardown",
        "resume_checkpoint_writers",
        "restore",
    ] {
        failure(
            fixture
                .post("/runtime/control", &json!({"t": tag}), None)
                .await,
            StatusCode::BAD_REQUEST,
            "unknown_frame",
        )
        .await;
    }
    for (method, path) in [
        (reqwest::Method::GET, "/runtime/checkpoints/test"),
        (reqwest::Method::PUT, "/runtime/checkpoints/test"),
        (
            reqwest::Method::POST,
            "/runtime/agents/agent-1/manager-ownership/legacy",
        ),
    ] {
        let response = fixture
            .client
            .request(method, format!("http://{}{path}", fixture.address))
            .header("x-cma-runtime-token", &fixture.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
    let ready: Value = fixture
        .client
        .get(format!("http://{}/readyz", fixture.address))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ready["phase"], "provisioned");
    assert!(!fixture.root.join("home/project").exists());
}
