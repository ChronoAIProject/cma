use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use axum::http::StatusCode;
#[cfg(target_os = "linux")]
use layer3_adapter::runtime_bootstrap::validate_reopen_batch_receipt;
use layer3_adapter::{
    owner_protocol::*, runtime_bootstrap::validate_bootstrap_receipt_for_home, wire::v4::*,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};

use crate::{config::RuntimeConfig, supervisor::Supervisor, writer_fence::SupervisorBoundary};

use super::ownership::tests::assert_receipt_bound_attachment;
#[cfg(target_os = "linux")]
use super::{conversation::tests::ready, ownership::tests::connect};

const SLOT: &str = "agent-1";
const WORKSPACE: &str = "workspace-1";
const HOME: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PURGE: &str = "/runtime/agents/agent-1/purge";

pub(super) struct Fixture {
    root: PathBuf,
    pub(super) address: SocketAddr,
    client: reqwest::Client,
    pub(super) token: String,
    pub(super) runtime: RuntimeIdentity,
    task: Option<tokio::task::JoinHandle<()>>,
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
            task: None,
        };
        let supervisor = fixture.start().await;
        (fixture, supervisor)
    }

    fn runtime_config(&self) -> RuntimeConfig {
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
        let supervisor = tokio::time::timeout(Duration::from_secs(5), async {
            // The previous boot can still be closing its SQLite connection.
            loop {
                match Supervisor::start(config.clone(), SupervisorBoundary::default()).await {
                    Err(error) if error.code == "mutation_ledger_writer_held" => {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    result => break result.unwrap(),
                }
            }
        })
        .await
        .expect("runtime ledger writer custody was released");
        self.runtime.boot_id = supervisor.boot_id().into();
        let auth = crate::control_auth::ControlAuth::from_token(self.token.clone()).unwrap();
        let router = super::router(Arc::clone(&supervisor)).layer(
            axum::middleware::from_fn_with_state(auth, crate::control_auth::authenticate),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        self.address = listener.local_addr().unwrap();
        self.task = Some(tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        }));
        supervisor
    }

    pub(super) async fn restart(&mut self) {
        let task = self.task.take().unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        self.client = reqwest::Client::new();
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

    async fn bootstrap(&self) -> BootstrapRuntimeResponse {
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
        if let Some(task) = self.task.take() {
            task.abort();
        }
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
async fn prepared_bootstrap_replays_installation_without_activating_credentials() {
    use layer3_adapter::wire::{RequestFrame, ResponseFrame};

    let fixture = Fixture::new().await;
    let payload = json!({"rt_op_id": "b".repeat(64), "install": {
        "commands": ["printf 'once\\n' >> install-runs"], "timeout_s": 5,
        "total_timeout_s": 10, "output_limit": 1024
    }});
    let path = BOOTSTRAP_PREPARED_RUNTIME_PATH;
    let request = fixture.envelope(1, 1, false, payload.clone());
    let first: BootstrapPreparedRuntimeResponse = fixture.receipt(path, &request, None).await;
    assert_eq!(
        first.receipt.rt_op_id,
        payload["rt_op_id"].as_str().unwrap()
    );
    assert_eq!(first.receipt.install_request_sha256.len(), 64);
    let takeover = fixture.envelope(2, 1, false, payload.clone());
    let replay: BootstrapPreparedRuntimeResponse = fixture.receipt(path, &takeover, None).await;
    assert_eq!(replay.authority_fence, 2);
    assert_eq!(replay.receipt, first.receipt);
    let stale = fixture.post(path, &request, None).await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert_eq!(
        stale.json::<MutationRefusal>().await.unwrap(),
        MutationRefusal::StaleFence { current_fence: 2 }
    );
    let request = RequestFrame::RuntimeStatus(layer3_adapter::RuntimeStatusRequest {
        sandbox_id: fixture.runtime.sandbox_id.clone(),
        generation: fixture.runtime.generation,
        home_identity: fixture.runtime.home_identity.clone(),
    });
    let ResponseFrame::RuntimeStatus(status) =
        fixture.receipt("/runtime/control", &request, None).await
    else {
        panic!("expected the prepared runtime status");
    };
    assert!(status.installation_ready);
    assert!(!status.credential_ready);

    let rotation = json!({
        "t": "rotate_credential",
        "d": fixture.envelope(3, 3, false, json!({
            "rt_op_id": id(3),
            "credential": credential(),
        })),
    });
    let rotated: ControlResponse = fixture.receipt("/runtime/control", &rotation, None).await;
    assert!(matches!(rotated, ControlResponse::RotateCredential(_)));

    let adopted = fixture.envelope(3, 1, false, payload);
    let replay: BootstrapPreparedRuntimeResponse = fixture.receipt(path, &adopted, None).await;
    assert_eq!(replay.receipt, first.receipt);
    failure(
        fixture
            .post(
                path,
                &fixture.envelope(
                    4,
                    4,
                    false,
                    json!({
                        "rt_op_id": id(4),
                        "install": commands(),
                    }),
                ),
                None,
            )
            .await,
        StatusCode::BAD_REQUEST,
        "prepared_bootstrap_already_owned",
    )
    .await;

    assert_eq!(
        std::fs::read(fixture.root.join("home/install-runs")).unwrap(),
        b"once\n"
    );
}

async fn interrupt_prepared_bootstrap(
    supervisor: &Supervisor,
    origin: u64,
    request: &Value,
    install: bool,
) -> Option<crate::failure::Result<BootstrapPreparedRuntimeReceipt>> {
    use crate::failure::RuntimeError;
    use crate::mutation_ledger::{Descendants, Fenced, Mutation, MutationLifetime, MutationScope};
    use crate::supervisor::mutation_fingerprint;

    let payload: BootstrapPreparedRuntimePayload = serde_json::from_value(request.clone()).unwrap();
    let mutation = Mutation {
        scope: MutationScope::Sandbox,
        action: "bootstrap_prepared_runtime",
        rt_op_id: payload.rt_op_id.clone(),
        originating_fence: origin,
        fingerprint: mutation_fingerprint(&payload).unwrap(),
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Home,
        historical_workspace: None,
        historical_worktree: None,
    };
    let (send, receive) = tokio::sync::oneshot::channel();
    let result: Fenced<BootstrapPreparedRuntimeReceipt> = supervisor
        .dispatch_mutation(
            origin,
            mutation,
            (payload, install, send),
            None,
            |supervisor, permit, started, (payload, install, send)| {
                Box::pin(async move {
                    assert!(!started);
                    if install {
                        let outcome = supervisor
                            .bootstrap_prepared_runtime_effect(permit, started, payload)
                            .await
                            .map(|receipt| receipt.expect("the original fence owns the effect"));
                        send.send(outcome).unwrap();
                    }
                    Err(RuntimeError::unavailable(
                        "fixture_settlement_interrupted",
                        "the mutation ledger has no terminal outcome yet",
                    ))
                })
            },
        )
        .await;
    assert_eq!(result.unwrap_err().code, "fixture_settlement_interrupted");
    receive.await.ok()
}

fn prepared_bootstrap_payload(operation: u64) -> Value {
    json!({"rt_op_id": id(operation), "install": {
        "commands": ["printf 'once\n' >> install-runs"], "timeout_s": 5,
        "total_timeout_s": 10, "output_limit": 1024
    }})
}

#[tokio::test]
async fn prepared_bootstrap_settles_started_install_after_restart_and_adoption() {
    let (mut fixture, supervisor) = Fixture::new_with_supervisor().await;
    let payload = prepared_bootstrap_payload(1);
    let expected = interrupt_prepared_bootstrap(&supervisor, 1, &payload, true)
        .await
        .unwrap()
        .unwrap();

    let mut mismatched = payload.clone();
    mismatched["rt_op_id"] = json!(id(2));
    mismatched["install"]["commands"] = json!(["touch unexpected-install"]);
    assert!(
        interrupt_prepared_bootstrap(&supervisor, 2, &mismatched, false)
            .await
            .is_none()
    );
    let old_boot = fixture.runtime.boot_id.clone();
    drop(supervisor);
    fixture.restart().await;
    assert_ne!(fixture.runtime.boot_id, old_boot);

    let rotation = json!({
        "t": "rotate_credential",
        "d": fixture.envelope(3, 3, false, json!({
            "rt_op_id": id(3),
            "credential": credential(),
        })),
    });
    let rotated: ControlResponse = fixture.receipt("/runtime/control", &rotation, None).await;
    assert!(matches!(rotated, ControlResponse::RotateCredential(_)));

    let path = BOOTSTRAP_PREPARED_RUNTIME_PATH;
    let request = fixture.envelope(4, 1, false, payload.clone());
    let recovered: BootstrapPreparedRuntimeResponse = fixture.receipt(path, &request, None).await;
    assert_eq!(recovered.authority_fence, 4);
    assert_eq!(recovered.receipt, expected);
    let settled: BootstrapPreparedRuntimeResponse = fixture
        .receipt(path, &fixture.envelope(5, 1, false, payload), None)
        .await;
    assert_eq!(settled.authority_fence, 5);
    assert_eq!(settled.receipt, expected);

    failure(
        fixture
            .post(path, &fixture.envelope(6, 2, false, mismatched), None)
            .await,
        StatusCode::BAD_REQUEST,
        "install_replay_mismatch",
    )
    .await;
    assert_eq!(
        std::fs::read(fixture.root.join("home/install-runs")).unwrap(),
        b"once\n"
    );
    assert!(!fixture.root.join("home/unexpected-install").exists());
}

#[tokio::test]
async fn prepared_bootstrap_started_without_completed_proof_cannot_run_commands() {
    let (fixture, supervisor) = Fixture::new_with_supervisor().await;
    let payload = prepared_bootstrap_payload(1);
    assert!(
        interrupt_prepared_bootstrap(&supervisor, 1, &payload, false)
            .await
            .is_none()
    );
    let path = BOOTSTRAP_PREPARED_RUNTIME_PATH;
    for fence in [2, 3] {
        failure(
            fixture
                .post(
                    path,
                    &fixture.envelope(fence, 1, false, payload.clone()),
                    None,
                )
                .await,
            StatusCode::SERVICE_UNAVAILABLE,
            "prepared_bootstrap_proof_unavailable",
        )
        .await;
    }
    assert!(!fixture.root.join("home/install-runs").exists());
}

async fn assert_prepared_bootstrap_terminal_failure(
    fixture: &Fixture,
    payload: &Value,
    fences: [u64; 2],
    code: &str,
    detail: &str,
) {
    for fence in fences {
        let response = fixture
            .post(
                BOOTSTRAP_PREPARED_RUNTIME_PATH,
                &fixture.envelope(fence, 1, false, payload.clone()),
                None,
            )
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["code"], code);
        assert_eq!(body["detail"], detail);
        assert_eq!(body["retryable"], false);
    }
}

#[tokio::test]
async fn prepared_bootstrap_replays_the_original_terminal_install_failure() {
    let (mut fixture, supervisor) = Fixture::new_with_supervisor().await;
    let mut payload = prepared_bootstrap_payload(1);
    payload["install"]["commands"] = json!(["printf 'once\\n' >> install-runs; exit 9"]);
    let original = interrupt_prepared_bootstrap(&supervisor, 1, &payload, true)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(original.code, "command_failed");
    assert!(!original.retryable);
    drop(supervisor);
    fixture.restart().await;

    assert_prepared_bootstrap_terminal_failure(
        &fixture,
        &payload,
        [2, 3],
        &original.code,
        &original.detail,
    )
    .await;
    assert_eq!(
        std::fs::read(fixture.root.join("home/install-runs")).unwrap(),
        b"once\n"
    );
}

#[tokio::test]
async fn prepared_bootstrap_replays_the_indeterminate_install_after_restart() {
    use crate::install::InstallIntent;
    use crate::install_state::{self, InstallRecord};

    let (mut fixture, supervisor) = Fixture::new_with_supervisor().await;
    let payload = prepared_bootstrap_payload(1);
    assert!(
        interrupt_prepared_bootstrap(&supervisor, 1, &payload, false)
            .await
            .is_none()
    );
    let config = fixture.runtime_config();
    let typed: BootstrapPreparedRuntimePayload = serde_json::from_value(payload.clone()).unwrap();
    let intent = InstallIntent::from_plan(typed.rt_op_id, typed.install);
    assert!(
        install_state::write_initial(&config, &InstallRecord::started(&config, &intent)).unwrap()
    );

    failure(
        fixture
            .post(
                BOOTSTRAP_PREPARED_RUNTIME_PATH,
                &fixture.envelope(2, 1, false, payload.clone()),
                None,
            )
            .await,
        StatusCode::SERVICE_UNAVAILABLE,
        "install_in_progress",
    )
    .await;
    drop(supervisor);
    fixture.restart().await;
    assert!(matches!(
        install_state::inspect(&config).unwrap(),
        Some(InstallRecord::Indeterminate { .. })
    ));
    assert_prepared_bootstrap_terminal_failure(
        &fixture,
        &payload,
        [3, 4],
        "install_outcome_unknown",
        "a prior installation stopped without recording its outcome",
    )
    .await;
    assert!(!config.home.join("install-runs").exists());
}

#[tokio::test]
async fn v4_replay_checks_fence_before_cached_receipt() {
    let fixture = Fixture::new().await;
    fixture.bootstrap().await;

    let rotation = |fence, origin, id, generation| {
        json!({
            "t": "rotate_credential",
            "d": fixture.envelope(fence, origin, false, json!({
                "rt_op_id": id,
                "credential": {"value":"fixture-only","custody_generation":generation},
            })),
        })
    };
    const CONTROL: &str = "/runtime/control";
    let first = rotation(1, 1, id(1), 2);
    let saved: ControlResponse = fixture.receipt(CONTROL, &first, None).await;
    let _: ControlResponse = fixture
        .receipt(CONTROL, &rotation(2, 2, id(2), 3), None)
        .await;

    let stale = fixture.post(CONTROL, &first, None).await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert_eq!(
        stale.json::<Value>().await.unwrap(),
        json!({"code": "stale_fence", "current_fence": 2})
    );

    let replay: ControlResponse = fixture
        .receipt(CONTROL, &rotation(3, 1, id(1), 2), None)
        .await;
    let (ControlResponse::RotateCredential(replay), ControlResponse::RotateCredential(saved)) =
        (replay, saved)
    else {
        panic!("expected credential rotation receipts");
    };
    assert_eq!(replay.authority_fence, 3);
    assert_eq!(replay.receipt, saved.receipt);
    failure(
        fixture.post(CONTROL, &rotation(3, 1, id(1), 4), None).await,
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
