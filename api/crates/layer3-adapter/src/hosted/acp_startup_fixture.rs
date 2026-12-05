use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::test_peer::{receive_json, respond, send_json, send_ready, settings, socket_pair, stop};
use super::{Bridge, ConversationUpdate};

/// Deliver synthetic ACP observations through the legacy bridge's startup queue.
pub async fn legacy_startup_updates(
    conversation_id: &str,
    notifications: Vec<Value>,
) -> Vec<ConversationUpdate> {
    const AGENT: &str = "agent-fixture";
    let (client, mut server) = socket_pair().await;
    let count = notifications.len();
    let (tx, mut rx) = mpsc::channel(count.max(1));
    let serve = async {
        send_ready(&mut server, AGENT).await;
        let initialize = receive_json(&mut server).await;
        assert_eq!(initialize["method"], "initialize");
        for update in notifications {
            send_json(
                &mut server,
                json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {"sessionId": conversation_id, "update": update},
                }),
            )
            .await;
        }
        respond(&mut server, &initialize, json!({})).await;
        let new_session = receive_json(&mut server).await;
        assert_eq!(new_session["method"], "session/new");
        respond(
            &mut server,
            &new_session,
            json!({"sessionId": conversation_id}),
        )
        .await;
        server
    };
    let open = Bridge::open_with_relay_policy(
        client,
        AGENT,
        "/workspace".into(),
        (settings(None, false), None, (false, None)),
        None,
        None,
        tx,
    );
    let (opened, _server) = tokio::join!(open, serve);
    let opened = opened.expect("legacy bridge opens");
    let mut updates = Vec::with_capacity(count);
    for _ in 0..count {
        updates.push(
            tokio::time::timeout(Duration::from_secs(2), rx.recv())
                .await
                .expect("startup queue drains")
                .expect("startup update"),
        );
    }
    stop(opened).await;
    updates
}
