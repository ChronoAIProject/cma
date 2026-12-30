use std::{future::Future, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use axum::http::StatusCode;
use cma_runtime_wire::owner_protocol::*;
use cma_runtime_wire::runtime_bootstrap::validate_bootstrap_receipt_for_home;
#[cfg(target_os = "linux")]
use cma_runtime_wire::runtime_bootstrap::validate_reopen_batch_receipt;
use cma_runtime_wire::wire::v4::*;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use tokio::{sync::oneshot, task::JoinHandle};

use crate::{
    config::RuntimeConfig,
    supervisor::Supervisor,
    test_http_response_shared::checked_json,
    test_owner_clock::{wall_timeout, OwnerClock},
};

use super::ownership::tests::assert_receipt_bound_attachment;
#[cfg(target_os = "linux")]
use super::{conversation::tests::ready, ownership::tests::connect};

const SLOT: &str = "agent-1";
const WORKSPACE: &str = "workspace-1";
const HOME: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PURGE: &str = "/runtime/agents/agent-1/purge";

#[test]
fn v4_supervisor_response_literals() {
    // These two local response types are serialize-only. The hosted client
    // consumes readiness as a map and decodes failures by HTTP status.
    let ready = super::Readiness {
        status: "ready",
        phase: "installed",
        boot_id: Some("boot".into()),
        desktop: Some("starting"),
    };
    let literal = r#"{"status":"ready","phase":"installed","boot_id":"boot","desktop":"starting"}"#;
    assert_eq!(serde_json::to_string(&ready).unwrap(), literal);
    let decoded: serde_json::Map<String, Value> = serde_json::from_str(literal).unwrap();
    assert_eq!(decoded["status"], ready.status);
    assert_eq!(decoded["phase"], ready.phase);
    assert_eq!(decoded["boot_id"].as_str(), ready.boot_id.as_deref());
    assert_eq!(decoded["desktop"].as_str(), ready.desktop);

    let failure = super::ProtocolFailure {
        t: "failure",
        code: "mutation_authority_conflict".into(),
        detail: "conflict".into(),
        retryable: false,
    };
    assert_eq!(
        serde_json::to_string(&failure).unwrap(),
        r#"{"t":"failure","code":"mutation_authority_conflict","detail":"conflict","retryable":false}"#,
    );
}

#[tokio::test]
async fn v4_posts_reach_the_router_at_literal_paths() {
    let fixture = Fixture::new().await;
    // An empty object reaches JSON extraction without dispatching a mutation.
    for path in [
        "/runtime/bootstrap",
        "/runtime/bootstrap/prepared",
        "/runtime/workspaces/initialize",
        "/runtime/workspaces/remove",
        "/runtime/agents/open-complete",
        "/runtime/agents/open-notice",
        "/runtime/agents/agent-1/purge",
        "/runtime/restore-reopen-batch",
        "/runtime/agents/agent-1/stale-turn/decline",
        "/runtime/agents/agent-1/stale-turn/stop",
        "/runtime/agents/agent-1/stale-turn/observe",
        "/runtime/agents/agent-1/manager-ownership/challenge",
        "/runtime/agents/agent-1/manager-ownership/confirm",
        "/runtime/agents/agent-1/manager-ownership/revoke",
        "/runtime/agents/agent-1/capacity-recovery",
        "/runtime/desktop/ownership/challenge",
        "/runtime/desktop/ownership/confirm",
        "/runtime/desktop/ownership/revoke",
        "/runtime/manager-ownership/challenge",
        "/runtime/manager-ownership/confirm",
        "/runtime/manager-ownership/watermark",
        "/runtime/manager-ownership/revoke",
    ] {
        let response = fixture.post(path, &json!({}), None).await;
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "POST {path}"
        );
    }
    // Control parses the tag itself instead of using the Json extractor.
    let response = fixture.post("/runtime/control", &json!({}), None).await;
    assert_eq!(
        response.status(),
        StatusCode::BAD_REQUEST,
        "POST /runtime/control"
    );
}

#[tokio::test]
async fn v4_gets_reach_the_router_at_literal_paths() {
    let fixture = Fixture::new().await;
    for (path, expected) in [
        ("/livez", StatusCode::OK),
        ("/ready", StatusCode::OK),
        ("/readyz", StatusCode::OK),
        ("/runtime/agents/agent-1/history", StatusCode::OK),
        // A plain GET reaches the WebSocket extractor without opening a stream.
        (
            "/runtime/agents/agent-1/conversation",
            StatusCode::BAD_REQUEST,
        ),
        ("/runtime/desktop", StatusCode::BAD_REQUEST),
    ] {
        let response = fixture
            .client
            .get(format!("http://{}{path}", fixture.address))
            .header("x-cma-runtime-token", &fixture.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "GET {path}");
    }
}

pub(super) struct Fixture {
    root: PathBuf,
    pub(super) address: SocketAddr,
    client: reqwest::Client,
    pub(super) token: String,
    pub(super) runtime: RuntimeIdentity,
    supervisor: Option<Arc<Supervisor>>,
    server: Option<(oneshot::Sender<()>, JoinHandle<()>)>,
}

impl Fixture {
    pub(super) async fn new() -> Self {
        Self::new_with_supervisor().await.0
    }

    pub(super) async fn new_with_supervisor() -> (Self, Arc<Supervisor>) {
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
            supervisor: None,
            server: None,
        };
        let supervisor = fixture.start().await;
        (fixture, supervisor)
    }

    pub(super) fn runtime_config(&self) -> RuntimeConfig {
        let transfer = self.root.join("transfer");
        let mut config = RuntimeConfig::for_test(self.root.join("home"));
        config.home_identity = Some(HOME.into());
        config.checkpoint_root = transfer.join("cma-checkpoints");
        config
            .process_env
            .insert("TMPDIR".into(), transfer.to_str().unwrap().into());
        config
    }

    async fn start(&mut self) -> Arc<Supervisor> {
        let config = self.runtime_config();
        let transfer = self.root.join("transfer");
        for path in [&config.home, &config.state_root, &transfer] {
            std::fs::create_dir_all(path).unwrap();
        }
        let supervisor = wall_timeout(
            Duration::from_secs(5),
            Supervisor::start_http_fixture(config),
        )
        .await
        .expect("runtime HTTP fixture did not start")
        .unwrap();
        self.runtime.boot_id = supervisor.boot_id().into();
        let auth = crate::control_auth::ControlAuth::from_token(self.token.clone()).unwrap();
        let router = super::router(Arc::clone(&supervisor)).layer(
            axum::middleware::from_fn_with_state(auth, crate::control_auth::authenticate),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        self.address = listener.local_addr().unwrap();
        let (shutdown, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await
                .unwrap();
        });
        self.server = Some((shutdown, task));
        self.supervisor = Some(Arc::clone(&supervisor));
        supervisor
    }

    pub(super) async fn restart(&mut self) {
        let (shutdown, mut task) = self.server.take().unwrap();
        self.client = reqwest::Client::new();
        shutdown.send(()).unwrap();
        // The accept loop can finish before its connections release the old router.
        // Join them before the next runtime tries to acquire ledger writer custody.
        match tokio::time::timeout(Duration::from_secs(5), &mut task).await {
            Ok(result) => result.unwrap(),
            Err(error) => {
                task.abort();
                panic!("runtime HTTP connections did not drain: {error}");
            }
        }
        let mut supervisor = self.supervisor.take().unwrap();
        wall_timeout(Duration::from_secs(5), async {
            // A WebSocket upgrade can finish after the HTTP connection drains.
            loop {
                match Arc::try_unwrap(supervisor) {
                    Ok(owned) => break owned.close_http_fixture().await,
                    Err(still_shared) => supervisor = still_shared,
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("old runtime ledger must close before restart");
        self.start().await;
    }

    pub(super) fn envelope(&self, fence: u64, origin: u64, slot: bool, request: Value) -> Value {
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

    pub(super) async fn post(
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
        request: &impl Serialize,
        owner: Option<&TransportOwner>,
    ) -> T {
        checked_json(self.post(path, request, owner).await, StatusCode::OK).await
    }

    pub(super) async fn confirm(&self, owner: &TransportOwner) {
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

    pub(super) async fn confirm_sandbox(&self, owner: &SandboxTransportOwner) {
        let challenge: SandboxOwnerChallenge = self
            .receipt(SANDBOX_OWNER_CHALLENGE_PATH, owner, None)
            .await;
        assert_eq!(&challenge.owner, owner);
        assert_eq!(challenge.valid_for_ms, SANDBOX_RECEIVER_LEASE_MS);
        let acknowledgement: SandboxOwnerAcknowledgement = self
            .receipt(
                SANDBOX_OWNER_CONFIRM_PATH,
                &SandboxOwnerConfirmation {
                    owner: owner.clone(),
                    nonce: challenge.nonce,
                },
                None,
            )
            .await;
        assert_eq!(&acknowledgement.owner, owner);
    }

    pub(super) async fn with_sandbox_renewals<T>(
        &self,
        owner: &SandboxTransportOwner,
        work: impl Future<Output = T>,
    ) -> T {
        let clock = OwnerClock::pause();
        let started = tokio::time::Instant::now();
        let result = wall_timeout(Duration::from_secs(10), async {
            self.confirm_sandbox(owner).await;
            clock
                .while_renewing(
                    SANDBOX_RECEIVER_LEASE_MS,
                    started,
                    || self.confirm_sandbox(owner),
                    work,
                )
                .await
        })
        .await;
        clock.resume().await;
        result.expect("runtime requests did not finish while renewing Sandbox ownership")
    }

    pub(super) async fn bootstrap(&self) -> BootstrapRuntimeResponse {
        let request: BootstrapRuntimeRequest = serde_json::from_value(self.envelope(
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
        ))
        .unwrap();
        let response = self.receipt(BOOTSTRAP_RUNTIME_PATH, &request, None).await;
        validate_bootstrap_receipt_for_home(&request, &response, &self.root.join("home")).unwrap();
        response
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some((_shutdown, task)) = self.server.take() {
            task.abort();
        }
        drop(self.supervisor.take());
        if let Err(error) = std::fs::remove_dir_all(&self.root) {
            eprintln!("could not clean runtime HTTP fixture: {error}");
        }
    }
}

#[tokio::test]
async fn v4_legacy_routes_are_absent() {
    let fixture = Fixture::new().await;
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
            .request(method.clone(), format!("http://{}{path}", fixture.address))
            .header("x-cma-runtime-token", &fixture.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path}");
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

pub(super) fn owner(epoch: u64) -> TransportOwner {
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

async fn bootstrap_open_and_attach(fixture: &Fixture, launch: &Value) -> OpenAgentCompleteResponse {
    let reply = fixture.bootstrap().await;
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
    assert_receipt_bound_attachment(fixture, &opened.receipt).await;
    opened
}

fn agent_launch() -> Value {
    json!({
        "program": "/bin/sh", "args": ["-c", r#"
while IFS= read -r request; do
    case "$request" in
        *session/new*)
            mkdir -p "$HOME/sessions" || exit 16
            printf '%s\n' '{"payload":{"id":"test-conversation"}}' > "$HOME/sessions/retained.jsonl" || exit 17
            result='{"sessionId":"test-conversation"}' ;;
        *session/load*) result='{}' ;;
        *session/prompt*)
            printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"test-conversation"}}'
            result='{"stopReason":"end_turn"}' ;;
        *) result='{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    esac
    id=$(printf '%s\n' "$request" | sed -nE 's/.*"id":[[:space:]]*("[^"]*"|[0-9]+).*/\1/p')
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#]
    })
}

#[cfg(not(target_os = "linux"))]
#[tokio::test]
async fn v4_bootstrap_initialize_open_and_attachment_round_trip() {
    let fixture = Fixture::new().await;
    bootstrap_open_and_attach(&fixture, &agent_launch()).await;
}

// Strict Stop must prove process finality before the boot and batch transition.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn v4_contract_routes_round_trip() {
    let mut fixture = Fixture::new().await;
    let launch = agent_launch();
    let opened = bootstrap_open_and_attach(&fixture, &launch).await;

    let confirmed = owner(2);
    let stop = json!({"t": "stop_agent", "d": fixture.envelope(2, 2, true, json!({
        "rt_op_id": id(16), "slot": SLOT
    }))});
    let ControlResponse::StopAgent(stopped) = fixture
        .receipt("/runtime/control", &stop, Some(&confirmed))
        .await
    else {
        panic!("expected a strict Stop receipt");
    };
    assert_eq!(stopped.receipt.live_processes, 0);

    let prior_boot = fixture.runtime.boot_id.clone();
    fixture.restart().await;
    assert_ne!(fixture.runtime.boot_id, prior_boot);
    let batch: RestoreAndReopenBatchRequest = serde_json::from_value(fixture.envelope(
        2,
        2,
        false,
        json!({
            "rt_op_id": id(15), "credential": credential(), "pending_dir_tombstones": [],
            "agents": [{"agent_id": SLOT, "conversation_id": opened.receipt.conversation_id,
                        "cwd": opened.receipt.resources.worktree_path,
                        "home": opened.receipt.resources.home, "launch": launch}]
        }),
    ))
    .unwrap();
    let reopened: RestoreAndReopenBatchResponse = fixture
        .receipt(RESTORE_AND_REOPEN_BATCH_PATH, &batch, None)
        .await;
    validate_reopen_batch_receipt(&batch, &reopened).unwrap();
    let [AgentReopenOutcome::Reopened(agent)] = reopened.receipt.agents.as_slice() else {
        panic!(
            "batch did not reopen the requested slot: {:?}",
            reopened.receipt.agents
        );
    };
    assert_eq!(agent.agent_id.as_str(), SLOT);
    assert_eq!(agent.conversation_id, opened.receipt.conversation_id);
    fixture.confirm(&confirmed).await;
    let mut socket = connect(
        &fixture,
        &fixture.runtime.boot_id,
        &reopened.receipt.rt_op_id,
        &agent.conversation_id,
        None,
        &confirmed,
    )
    .await
    .unwrap();
    let attached = ready(&mut socket).await;
    assert_eq!(
        attached["reattachedOutput"]["boundary"]["acknowledged_through"],
        0
    );
    assert_eq!(attached["agentId"], SLOT);
    // Verify the lazily materialized bridge handles a fresh initialize + session/load cleanly.
    use futures_util::SinkExt as _;
    use tokio_tungstenite::tungstenite::Message as ClientMessage;
    socket
        .send(ClientMessage::Binary(crate::lanes::frame(
            crate::lanes::CONVERSATION,
            br#"{"jsonrpc":"2.0","id":"attach-init","method":"initialize","params":{"protocolVersion":1}}"#,
        )))
        .await
        .unwrap();
    let init_reply = super::conversation::tests::next(&mut socket)
        .await
        .into_data();
    assert_eq!(init_reply[0], crate::lanes::ACKNOWLEDGED_CONVERSATION);
    let init_json: Value = serde_json::from_slice(&init_reply[25..]).unwrap();
    assert_eq!(init_json["id"], "attach-init");
    assert_eq!(init_json["result"]["protocolVersion"], 1);
    socket.close(None).await.unwrap();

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
    let purge = purge_request(&fixture, 3, 3);
    let purged: PurgeAgentSlotResponse = fixture.receipt(PURGE, &purge, Some(&owner(2))).await;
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
}

#[tokio::test]
async fn v4_negotiated_status_watermark_and_restore_batch_status() {
    let mut fixture = Fixture::new().await;
    fixture.bootstrap().await;
    fixture.restart().await;

    let status_frame = json!({
        "t": "runtime_status",
        "sandbox_id": fixture.runtime.sandbox_id,
        "generation": fixture.runtime.generation,
        "home_identity": fixture.runtime.home_identity,
    });
    let response = fixture
        .client
        .post(format!("http://{}/runtime/control", fixture.address))
        .header("x-cma-runtime-token", &fixture.token)
        .header(
            reqwest::header::ACCEPT,
            super::runtime_status::RUNTIME_STATUS_WATERMARK_MEDIA_TYPE,
        )
        .json(&status_frame)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["t"], "runtime_status");
    assert_eq!(body["boot_id"], fixture.runtime.boot_id);
    assert_eq!(body["owner_watermark"]["record"]["state"], "absent");

    let sandbox_owner = SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        runtime: fixture.runtime.clone(),
        instance_id: "am-test-1".into(),
        epoch: 3,
    };
    let challenge: SandboxOwnerChallenge = fixture
        .receipt(SANDBOX_OWNER_CHALLENGE_PATH, &sandbox_owner, None)
        .await;
    let _: SandboxOwnerAcknowledgement = fixture
        .receipt(
            SANDBOX_OWNER_CONFIRM_PATH,
            &SandboxOwnerConfirmation {
                owner: sandbox_owner.clone(),
                nonce: challenge.nonce,
            },
            None,
        )
        .await;

    let response = fixture
        .client
        .post(format!("http://{}/runtime/control", fixture.address))
        .header("x-cma-runtime-token", &fixture.token)
        .header(
            reqwest::header::ACCEPT,
            super::runtime_status::RUNTIME_STATUS_WATERMARK_MEDIA_TYPE,
        )
        .json(&status_frame)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["owner_watermark"]["record"]["state"], "present");
    assert_eq!(body["owner_watermark"]["record"]["owner"]["epoch"], 3);
    assert_eq!(body["owner_watermark"]["record"]["retired"], false);

    let batch = fixture.envelope(
        2,
        2,
        false,
        json!({
            "rt_op_id": id(25),
            "credential": credential(),
            "pending_dir_tombstones": [],
            "agents": []
        }),
    );
    let response = fixture
        .client
        .post(format!(
            "http://{}{RESTORE_AND_REOPEN_BATCH_PATH}",
            fixture.address
        ))
        .header("x-cma-runtime-token", &fixture.token)
        .header(SANDBOX_OWNER_HEADER, sandbox_owner.header().unwrap())
        .header(
            reqwest::header::ACCEPT,
            super::runtime_status::RESTORE_BATCH_WITH_STATUS_MEDIA_TYPE,
        )
        .json(&batch)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["authority_fence"], 2);
    assert_eq!(body["receipt"]["rt_op_id"], id(25));
    let runtime_status: cma_runtime_wire::runtime_status::RuntimeStatus =
        serde_json::from_value(body["runtime_status"].clone()).unwrap();
    assert_eq!(runtime_status.boot_id, fixture.runtime.boot_id);
    assert!(runtime_status.installation_ready && runtime_status.credential_ready);
    assert_eq!(runtime_status.agent_processes, 0);
}

#[path = "v4_open_notice_tests.rs"]
mod open_notice_tests;
#[path = "v4_prepared_bootstrap_tests.rs"]
mod prepared_bootstrap_tests;
#[path = "v4_prepared_status_tests.rs"]
mod prepared_status_tests;
#[path = "v4_receipt_replay_tests.rs"]
mod receipt_replay_tests;
