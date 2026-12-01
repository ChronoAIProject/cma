use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use tokio_tungstenite::tungstenite::Message;

use super::{Bridge, HostedAgentOpenSettings, OpenedBridge, Socket, LANE_CONVERSATION};

pub(in crate::hosted) type ServerSocket = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

pub(in crate::hosted) async fn socket_pair() -> (Socket, ServerSocket) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("WebSocket fixture binds");
    let address = listener.local_addr().expect("WebSocket fixture address");
    let server = async move {
        let (stream, _) = listener.accept().await.expect("WebSocket fixture accepts");
        tokio_tungstenite::accept_async(stream)
            .await
            .expect("server handshake succeeds")
    };
    let client = tokio_tungstenite::connect_async(format!("ws://{address}/conversation"));
    let (client, server) = tokio::join!(client, server);
    (
        Box::new(client.expect("client handshake succeeds").0),
        server,
    )
}

pub(in crate::hosted) async fn send_ready(server: &mut ServerSocket, agent_id: &str) {
    server
        .send(Message::Text(
            serde_json::json!({
                "t": "ready",
                "wireVersion": 1,
                "lanes": ["ctl", "conv"],
                "agentId": agent_id,
            })
            .to_string(),
        ))
        .await
        .expect("Ready sends");
}

pub(in crate::hosted) async fn receive_json(server: &mut ServerSocket) -> serde_json::Value {
    let frame = tokio::time::timeout(Duration::from_secs(2), server.next())
        .await
        .expect("client frame arrives")
        .expect("client socket remains open")
        .expect("client frame is readable");
    let Message::Binary(frame) = frame else {
        panic!("expected binary ACP frame, received {frame:?}");
    };
    assert_eq!(frame.first(), Some(&LANE_CONVERSATION));
    serde_json::from_slice(&frame[1..]).expect("client ACP frame is JSON")
}

pub(in crate::hosted) async fn send_json(server: &mut ServerSocket, value: serde_json::Value) {
    let mut frame = vec![LANE_CONVERSATION];
    frame.extend(serde_json::to_vec(&value).expect("server ACP frame serializes"));
    server
        .send(Message::Binary(frame))
        .await
        .expect("server ACP frame sends");
}

pub(in crate::hosted) async fn respond(
    server: &mut ServerSocket,
    request: &serde_json::Value,
    result: serde_json::Value,
) {
    send_json(
        server,
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": request["id"].clone(),
            "result": result,
        }),
    )
    .await;
}

pub(in crate::hosted) fn settings(
    permission_mode: Option<&str>,
    own_credential: bool,
) -> HostedAgentOpenSettings {
    HostedAgentOpenSettings {
        coordinated_ingress: false,
        retained_json: false,
        bounded_raw_output: false,
        bounded_permission_state: false,
        output_json_budget: false,
        shared_runtime_output: false,
        already_initialized_error: Some(serde_json::json!({
            "code": -32603, "message": "Internal error",
            "data": { "details": "Already initialized" },
        })),
        open_completion: None,
        context_refresh: None,
        permission_mode: permission_mode.map(str::to_string),
        own_credential,
        channel_tool: None,
        provider_tool: None,
        access_tool: None,
        recovered_prompt: None,
        recovered_context_sequence: None,
    }
}

pub(in crate::hosted) async fn stop<C, B: std::ops::Deref<Target = Bridge>>(
    opened: OpenedBridge<C, B>,
) {
    opened.bridge.retire().await;
    opened.reader.abort();
    opened.relay.abort();
    let _ = opened.reader.await;
    let _ = opened.relay.await;
}
