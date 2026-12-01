use std::{net::SocketAddr, path::PathBuf};

use axum::http::StatusCode;
use layer3_adapter::{owner_protocol::*, wire::v4::*};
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

    async fn bootstrap(&self) -> BootstrapRuntimeResponse {
        let request = self.envelope(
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
        self.receipt(BOOTSTRAP_RUNTIME_PATH, &request, None).await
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

async fn assert_receipt_bound_attachment(fixture: &Fixture, receipt: &OpenAgentCompleteReceipt) {
    use super::conversation::tests::{acknowledge_prefix, next, ready};
    use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Error};
    let first = owner(1);
    fixture.confirm(&first).await;
    let endpoint = format!(
        "ws://{}/runtime/agents/{SLOT}/conversation",
        fixture.address
    );
    let connect = |boot: &str, operation: &str, stream: Option<&str>, owner: &TransportOwner| {
        let mut url = reqwest::Url::parse(&endpoint).unwrap();
        url.query_pairs_mut().append_pair("outputAck", "1");
        if !boot.is_empty() {
            url.query_pairs_mut()
                .append_pair("bootId", boot)
                .append_pair("rtOpId", operation)
                .append_pair("conversationId", &receipt.conversation_id.0);
        }
        if let Some(stream) = stream {
            url.query_pairs_mut().append_pair("streamId", stream);
        }
        let mut request = url.as_str().into_client_request().unwrap();
        request
            .headers_mut()
            .insert("x-cma-runtime-token", fixture.token.parse().unwrap());
        request
            .headers_mut()
            .insert(OWNER_HEADER, owner.header().unwrap().parse().unwrap());
        tokio_tungstenite::connect_async(request)
    };
    let boot = fixture.runtime.boot_id.as_str();
    for (boot, operation, stream) in [
        ("", "", None),
        ("another-boot", receipt.rt_op_id.as_str(), None),
        (boot, "another-operation", None),
        (
            boot,
            receipt.rt_op_id.as_str(),
            Some("00000000-0000-0000-0000-000000000000"),
        ),
    ] {
        let Error::Http(response) = connect(boot, operation, stream, &first).await.unwrap_err()
        else {
            panic!("attachment must be refused before the upgrade");
        };
        assert_eq!(response.status().as_u16(), 409);
        let body: Value = serde_json::from_slice(response.body().as_deref().unwrap()).unwrap();
        assert_eq!(body["code"], "output_reattachment_refused");
    }
    let (mut socket, _) = connect(boot, &receipt.rt_op_id, None, &first)
        .await
        .unwrap();
    let initial = ready(&mut socket).await;
    let stream = initial["outputAcknowledgement"]["streamId"]
        .as_str()
        .unwrap();
    assert_eq!(
        initial["reattachedOutput"]["boundary"]["acknowledged_through"],
        0
    );
    let (digest, terminal) = acknowledge_prefix(
        &mut socket,
        stream.parse().unwrap(),
        &receipt.conversation_id,
    )
    .await;
    socket.close(None).await.unwrap();
    let successor = owner(2);
    fixture.confirm(&successor).await;
    assert!(matches!(
        connect(boot, &receipt.rt_op_id, None, &first).await,
        Err(Error::Http(response)) if response.status().as_u16() == 400
    ));
    assert!(matches!(
        connect(boot, &receipt.rt_op_id, None, &successor).await,
        Err(Error::Http(response)) if response.status().as_u16() == 409
    ));
    let (mut socket, _) = connect(boot, &receipt.rt_op_id, Some(stream), &successor)
        .await
        .unwrap();
    let resumed = ready(&mut socket).await;
    let output = &resumed["reattachedOutput"];
    assert_eq!(output["boundary"]["acknowledged_through"], 1);
    assert_eq!(output["boundary"]["stream_id"], stream);
    assert_eq!(output["acknowledgedPayloadSha256"], digest);
    assert_eq!(next(&mut socket).await, terminal);
    socket.close(None).await.unwrap();
}

#[tokio::test]
async fn v4_contract_routes_round_trip() {
    let fixture = Fixture::new().await;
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

    let launch = json!({
        "program": "/bin/sh", "args": ["-c", r#"
while IFS= read -r request; do
    case "$request" in
        *session/new*) result='{"sessionId":"test-conversation"}' ;;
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
    assert_receipt_bound_attachment(&fixture, &opened.receipt).await;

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
