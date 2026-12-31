use super::*;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use tokio_tungstenite::{tungstenite::Message as ClientMessage, MaybeTlsStream, WebSocketStream};

pub(in crate::link) type ClientSocket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

pub(in crate::link) async fn next(socket: &mut ClientSocket) -> ClientMessage {
    tokio::time::timeout(std::time::Duration::from_secs(3), socket.next())
        .await
        .expect("conversation message deadline")
        .unwrap()
        .unwrap()
}

pub(in crate::link) async fn ready(socket: &mut ClientSocket) -> Value {
    serde_json::from_str(&next(socket).await.into_text().unwrap()).unwrap()
}

pub(in crate::link) async fn acknowledge_prefix(
    socket: &mut ClientSocket,
    stream: Uuid,
    conversation: &ConversationId,
) -> (String, ClientMessage) {
    let prompt = |sequence| {
        let id =
            cma_runtime_wire::prompt_identity::PromptIdentity::new(&conversation.0, 1, sequence);
        let value = json!({
            "jsonrpc":"2.0", "id":id.as_str(), "method":"session/prompt",
            "params":{"sessionId":conversation,"prompt":[]}
        });
        ClientMessage::Binary(lanes::frame(
            lanes::CONVERSATION,
            value.to_string().as_bytes(),
        ))
    };
    socket.send(prompt(1)).await.unwrap();
    let prefix = next(socket).await.into_data();
    assert_eq!(prefix[0], lanes::ACKNOWLEDGED_CONVERSATION);
    assert_eq!(
        lanes::output_acknowledgement(&prefix[1..25]),
        Some((stream, 1))
    );
    let terminal = next(socket).await;

    let mut ack = lanes::acknowledged_frame(stream, 1, b"");
    ack[0] = lanes::OUTPUT_ACKNOWLEDGEMENT;
    socket.send(ClientMessage::Binary(ack)).await.unwrap();
    // The second prompt shares the input lane with the ACK, so its first
    // output proves the ACK was processed before the ownership transfer.
    socket.send(prompt(2)).await.unwrap();
    let after_ack = next(socket).await.into_data();
    assert_eq!(
        lanes::output_acknowledgement(&after_ack[1..25]),
        Some((stream, 3))
    );
    (
        crate::command::hex(&Sha256::digest(&prefix[25..])),
        terminal,
    )
}

#[test]
fn conversation_owner_header_preserves_cardinality_and_refusal() {
    use axum::http::HeaderValue;
    use cma_runtime_wire::owner_protocol::{TransportOwner, OWNER_HEADER};

    let mut headers = HeaderMap::new();
    assert_eq!(ownership_header(&headers).unwrap(), None);

    const OWNER: &str = "eyJwcm90b2NvbCI6MSwiYWdlbnRfaWQiOiJhZ2VudC1kZW1vIiwiaW5zdGFuY2VfaWQiOiJtYW5hZ2VyLWRlbW8iLCJlcG9jaCI6N30";
    headers.append(OWNER_HEADER, HeaderValue::from_static(OWNER));
    assert_eq!(
        ownership_header(&headers).unwrap(),
        Some(TransportOwner {
            protocol: 1,
            agent_id: "agent-demo".into(),
            instance_id: "manager-demo".into(),
            epoch: 7,
        })
    );

    headers.append(OWNER_HEADER, HeaderValue::from_static(OWNER));
    let duplicate = ownership_header(&headers).unwrap_err();
    assert_eq!(duplicate.code, "manager_ownership_invalid");
    assert_eq!(duplicate.detail, "invalid ownership header");
    assert!(!duplicate.retryable);

    for raw in [b"invalid%".as_slice(), &[0x80u8]] {
        headers.clear();
        headers.append(OWNER_HEADER, HeaderValue::from_bytes(raw).unwrap());
        let malformed = ownership_header(&headers).unwrap_err();
        assert_eq!(malformed.code, "manager_ownership_invalid");
        assert_eq!(malformed.detail, "invalid ownership header");
        assert!(!malformed.retryable);
    }
}
