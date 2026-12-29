use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use cma_runtime_wire::agent::{AgentLaunch, AgentSlot};
use cma_runtime_wire::runtime::RuntimeCredential;
use cma_runtime_wire::wire::v4::CredentialPlan;
use cma_runtime_wire::wire::{RequestFrame, ResponseFrame, WireOperation};
use futures_util::{SinkExt as _, StreamExt as _};
use tokio_tungstenite::tungstenite::Message as ClientMessage;

use super::*;
use crate::lanes;

#[path = "link_agent_resources_tests.rs"]
mod agent_resources;
#[path = "link_workspace_recovery_tests.rs"]
mod workspace_recovery;

fn root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("cma-link-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(root.with_extension("checkpoints"));
    let _ = std::fs::remove_dir_all(root.with_extension("runtime-state"));
    root
}

fn supervisor(home: PathBuf) -> Arc<Supervisor> {
    Supervisor::new(
        crate::config::RuntimeConfig::for_test(home),
        crate::writer_fence::SupervisorBoundary::default(),
    )
    .unwrap()
}

pub(super) async fn serve(
    supervisor: Arc<Supervisor>,
) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, router(supervisor)).await.unwrap();
    });
    (address, server)
}

#[tokio::test]
async fn desktop_route_is_typed_404_for_a_non_machine_runtime() {
    let home = root("desktop-unavailable");
    let supervisor = supervisor(home.clone());
    let (address, server) = serve(supervisor).await;
    let error = tokio_tungstenite::connect_async(format!("ws://{address}/runtime/desktop"))
        .await
        .expect_err("non-machine runtimes must reject desktop upgrades");
    match error {
        tokio_tungstenite::tungstenite::Error::Http(response) => {
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
        }
        other => panic!("unexpected desktop upgrade error: {other:?}"),
    }
    server.abort();
    let _ = server.await;
    std::fs::remove_dir_all(home).unwrap();
}

async fn exchange(
    client: &reqwest::Client,
    address: SocketAddr,
    frame: &RequestFrame,
) -> ResponseFrame {
    let response = client
        .post(format!("http://{address}/runtime/control"))
        .json(frame)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.json().await.unwrap()
}

async fn prepare_test_installation(supervisor: &Supervisor, operation: &str) {
    supervisor
        .prepare_installation_for_test(&crate::install::InstallIntent::new(operation, Vec::new()))
        .await
        .unwrap();
}

async fn install_and_credential(supervisor: &Supervisor) {
    prepare_test_installation(supervisor, "install-link").await;
    supervisor
        .install_credential_for_test(
            "credential-fixture",
            &CredentialPlan {
                value: RuntimeCredential::new("credential-fixture"),
                custody_generation: Some(1),
                github_route: None,
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn retained_control_frames_round_trip_over_http() {
    let home = root("control");
    let supervisor = supervisor(home.clone());
    let (address, server) = serve(Arc::clone(&supervisor)).await;
    let client = reqwest::Client::new();

    install_and_credential(&supervisor).await;
    let resources = exchange(&client, address, &RequestFrame::Resources).await;
    assert!(matches!(resources, ResponseFrame::Resources(_)));
    assert_eq!(supervisor.phase().await, Phase::Credentialed);

    server.abort();
    let _ = server.await;
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn unknown_tag_is_http_400_and_cannot_mutate_lifecycle() {
    let home = root("unknown");
    let supervisor = supervisor(home.clone());
    let (address, server) = serve(Arc::clone(&supervisor)).await;
    let response = reqwest::Client::new()
        .post(format!("http://{address}/runtime/control"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(r#"{"t":"install_and_credential","commands":[]}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["t"], "failure");
    assert_eq!(body["code"], "unknown_frame");
    assert_eq!(supervisor.phase().await, Phase::Provisioned);

    server.abort();
    let _ = server.await;
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn malformed_known_tag_returns_failure_for_that_operation() {
    let home = root("malformed");
    let supervisor = supervisor(home.clone());
    let (address, server) = serve(Arc::clone(&supervisor)).await;
    let response = reqwest::Client::new()
        .post(format!("http://{address}/runtime/control"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(r#"{"t":"runtime_status","sandbox_id":"fixture"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let frame: ResponseFrame = response.json().await.unwrap();
    let failure = frame.failure().expect("known malformed frame is typed");
    assert_eq!(failure.operation, WireOperation::RuntimeStatus);
    assert_eq!(failure.code, "malformed_frame");
    assert_eq!(supervisor.phase().await, Phase::Provisioned);

    server.abort();
    let _ = server.await;
    std::fs::remove_dir_all(home).unwrap();
}

pub(super) async fn echo_supervisor(name: &str) -> (PathBuf, Arc<Supervisor>) {
    let home = root(name);
    let supervisor = supervisor(home.clone());
    let launch = AgentLaunch {
        operation_id: "a".repeat(64),
        request_sha256: "b".repeat(64),
        agent_id: AgentSlot::new("agent-1"),
        cwd: home.to_str().unwrap().into(),
        home: home.to_str().unwrap().into(),
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            "while IFS= read -r line; do printf '%s\\n' \"$line\"; done".into(),
        ],
        env: BTreeMap::new(),
    };
    supervisor.start_bridge_for_test(launch).await.unwrap();
    (home, supervisor)
}

#[tokio::test]
async fn websocket_announces_and_relays_the_opaque_conversation_lane() {
    let (home, supervisor) = echo_supervisor("websocket").await;
    let (address, server) = serve(Arc::clone(&supervisor)).await;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/runtime/agents/agent-1/conversation"
    ))
    .await
    .unwrap();
    let ready = tokio::time::timeout(Duration::from_secs(2), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ready: serde_json::Value = serde_json::from_str(&ready.into_text().unwrap()).unwrap();
    assert_eq!(ready["t"], "ready");
    assert_eq!(ready["wireVersion"], lanes::WIRE_VERSION);
    assert_eq!(ready["agentId"], "agent-1");
    assert!(ready.get("outputAcknowledgement").is_none());

    let payload = br#"{"jsonrpc":"2.0","id":7}"#;
    socket
        .send(ClientMessage::Binary(lanes::frame(
            lanes::CONVERSATION,
            payload,
        )))
        .await
        .unwrap();
    let echoed = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match socket.next().await.unwrap().unwrap() {
                ClientMessage::Binary(bytes) => break bytes,
                ClientMessage::Close(_) => panic!("conversation closed before echo"),
                _ => {}
            }
        }
    })
    .await
    .expect("agent echoed the conversation frame");
    assert_eq!(echoed, lanes::frame(lanes::CONVERSATION, payload));
    socket.close(None).await.unwrap();
    let bridge = supervisor.bridge("agent-1").await.unwrap();
    let retained = bridge.retained_output.snapshot(0).await.unwrap();
    // Legacy delivery has no durable ACK and must not fill the retained window.
    assert!(retained.frames.is_empty());
    bridge.terminate().await.unwrap();

    server.abort();
    let _ = server.await;
    std::fs::remove_dir_all(home).unwrap();
}

pub(super) type ClientSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub(super) async fn reliable_socket(address: SocketAddr) -> (ClientSocket, uuid::Uuid) {
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/runtime/agents/agent-1/conversation?outputAck=1"
    ))
    .await
    .unwrap();
    let ready = next_conversation_message(&mut socket).await;
    let ready: serde_json::Value = serde_json::from_str(&ready.into_text().unwrap()).unwrap();
    assert_eq!(ready["wireVersion"], 1);
    assert_eq!(ready["outputAcknowledgement"]["version"], 1);
    let stream =
        uuid::Uuid::parse_str(ready["outputAcknowledgement"]["streamId"].as_str().unwrap())
            .unwrap();
    (socket, stream)
}

pub(super) async fn next_conversation_message(socket: &mut ClientSocket) -> ClientMessage {
    tokio::time::timeout(Duration::from_secs(2), socket.next())
        .await
        .expect("conversation message deadline")
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn legacy_first_bridge_stays_legacy_when_a_new_api_requests_acknowledgements() {
    let (home, supervisor) = echo_supervisor("legacy-first").await;
    let (address, server) = serve(Arc::clone(&supervisor)).await;
    let endpoint = format!("ws://{address}/runtime/agents/agent-1/conversation");
    let (mut legacy, _) = tokio_tungstenite::connect_async(endpoint.as_str())
        .await
        .unwrap();
    assert!(matches!(
        next_conversation_message(&mut legacy).await,
        ClientMessage::Text(_)
    ));
    legacy
        .send(ClientMessage::Binary(lanes::frame(
            lanes::CONVERSATION,
            b"already recorded",
        )))
        .await
        .unwrap();
    assert_eq!(
        next_conversation_message(&mut legacy).await,
        ClientMessage::Binary(lanes::frame(lanes::CONVERSATION, b"already recorded"))
    );
    legacy.close(None).await.unwrap();

    let (mut upgraded_api, _) = tokio_tungstenite::connect_async(format!("{endpoint}?outputAck=1"))
        .await
        .unwrap();
    let ready = next_conversation_message(&mut upgraded_api)
        .await
        .into_text()
        .unwrap();
    let ready: serde_json::Value = serde_json::from_str(&ready).unwrap();
    assert!(ready.get("outputAcknowledgement").is_none());
    upgraded_api
        .send(ClientMessage::Binary(lanes::frame(
            lanes::CONVERSATION,
            b"next turn",
        )))
        .await
        .unwrap();
    // The legacy output is absent; the first native output belongs to this request.
    assert_eq!(
        next_conversation_message(&mut upgraded_api).await,
        ClientMessage::Binary(lanes::frame(lanes::CONVERSATION, b"next turn"))
    );
    upgraded_api.close(None).await.unwrap();
    supervisor
        .bridge("agent-1")
        .await
        .unwrap()
        .terminate()
        .await
        .unwrap();
    server.abort();
    let _ = server.await;
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn reliable_first_bridge_rejects_a_legacy_downgrade_before_websocket_upgrade() {
    let (home, supervisor) = echo_supervisor("reliable-first").await;
    let (address, server) = serve(Arc::clone(&supervisor)).await;
    let (mut reliable, _) = reliable_socket(address).await;
    reliable.close(None).await.unwrap();
    let result = tokio_tungstenite::connect_async(format!(
        "ws://{address}/runtime/agents/agent-1/conversation"
    ))
    .await;
    let tokio_tungstenite::tungstenite::Error::Http(response) = result.unwrap_err() else {
        panic!("legacy downgrade must fail before WebSocket upgrade");
    };
    assert_eq!(response.status().as_u16(), StatusCode::CONFLICT.as_u16());
    let body: serde_json::Value =
        serde_json::from_slice(response.body().as_deref().unwrap()).unwrap();
    assert_eq!(body["code"], "output_acknowledgement_required");
    supervisor
        .bridge("agent-1")
        .await
        .unwrap()
        .terminate()
        .await
        .unwrap();
    server.abort();
    let _ = server.await;
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn reliable_websocket_replays_terminal_after_disconnect_and_releases_only_after_ack() {
    use sha2::Digest as _;

    let (home, supervisor) = echo_supervisor("reliable-replay").await;
    let (address, server) = serve(Arc::clone(&supervisor)).await;
    let (mut first, stream) = reliable_socket(address).await;
    let terminal = br#"{"jsonrpc":"2.0","id":"prompt-1","result":{"stopReason":"end_turn"}}"#;
    first
        .send(ClientMessage::Binary(lanes::frame(
            lanes::CONVERSATION,
            terminal,
        )))
        .await
        .unwrap();
    let first_terminal = next_conversation_message(&mut first).await;
    assert_eq!(
        first_terminal,
        ClientMessage::Binary(lanes::acknowledged_frame(stream, 1, terminal))
    );
    first.close(None).await.unwrap();

    let (mut replacement, replacement_stream) = reliable_socket(address).await;
    assert_eq!(replacement_stream, stream);
    assert_eq!(
        next_conversation_message(&mut replacement).await,
        first_terminal
    );
    let mut acknowledgement = lanes::acknowledged_frame(stream, 1, b"");
    acknowledgement[0] = lanes::OUTPUT_ACKNOWLEDGEMENT;
    replacement
        .send(ClientMessage::Binary(acknowledgement))
        .await
        .unwrap();
    replacement
        .send(ClientMessage::Binary(lanes::frame(
            lanes::CONVERSATION,
            b"next",
        )))
        .await
        .unwrap();
    assert_eq!(
        next_conversation_message(&mut replacement).await,
        ClientMessage::Binary(lanes::acknowledged_frame(stream, 2, b"next"))
    );
    let retained = supervisor.bridge("agent-1").await.unwrap();
    let evidence = retained.retained_output.recovery_evidence().await.unwrap();
    assert_eq!(
        (
            evidence.boundary.stream_id,
            evidence.boundary.acknowledged_through,
            evidence.acknowledged_payload_sha256,
        ),
        (
            stream.to_string(),
            1,
            Some(sha2::Sha256::digest(terminal).into())
        )
    );
    replacement.close(None).await.unwrap();

    let (mut third, _) = reliable_socket(address).await;
    assert_eq!(
        next_conversation_message(&mut third).await,
        ClientMessage::Binary(lanes::acknowledged_frame(stream, 2, b"next"))
    );
    third.close(None).await.unwrap();
    supervisor
        .bridge("agent-1")
        .await
        .unwrap()
        .terminate()
        .await
        .unwrap();
    server.abort();
    let _ = server.await;
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn reliable_terminal_remains_reachable_after_native_exit_until_final_ack() {
    let (home, supervisor) = echo_supervisor("reliable-exited").await;
    let bridge = supervisor.bridge("agent-1").await.unwrap();
    let (address, server) = serve(Arc::clone(&supervisor)).await;
    let (mut first, stream) = reliable_socket(address).await;
    let terminal = br#"{"jsonrpc":"2.0","id":"prompt-1","result":{"stopReason":"end_turn"}}"#;
    first
        .send(ClientMessage::Binary(lanes::frame(
            lanes::CONVERSATION,
            terminal,
        )))
        .await
        .unwrap();
    let expected = next_conversation_message(&mut first).await;
    first.close(None).await.unwrap();
    bridge.terminate().await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), bridge.ended())
        .await
        .unwrap();
    assert!(Arc::ptr_eq(
        &bridge,
        &supervisor.bridge("agent-1").await.unwrap()
    ));

    let (mut replacement, replay_stream) = reliable_socket(address).await;
    assert_eq!(replay_stream, stream);
    assert_eq!(next_conversation_message(&mut replacement).await, expected);
    let mut acknowledgement = lanes::acknowledged_frame(stream, 1, b"");
    acknowledgement[0] = lanes::OUTPUT_ACKNOWLEDGEMENT;
    replacement
        .send(ClientMessage::Binary(acknowledgement))
        .await
        .unwrap();
    assert!(matches!(
        next_conversation_message(&mut replacement).await,
        ClientMessage::Close(_)
    ));
    server.abort();
    let _ = server.await;
    std::fs::remove_dir_all(home).unwrap();
}

#[path = "link_native_stop_trace_tests.rs"]
mod native_stop_trace;
