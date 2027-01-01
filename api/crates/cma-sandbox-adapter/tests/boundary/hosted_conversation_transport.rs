use cma_sandbox_adapter::{
    hosted_attachment_order_policy::AttachmentDomain,
    hosted_conversation_transport::{
        connect_native_conversation, connect_provider_conversation, ConversationConnectError,
    },
    hosted_link_policy::{link_stamp_matches, mutation_link_precedes, LinkStamp},
    hosted_native_http_lane::NativeHttpLane,
    hosted_transport_policy::{
        capacity_recovery_prompt_confirmed, hosted_attached_conversation,
        hosted_bound_file_matches, hosted_status_lane, retained_attachment_authorized,
    },
};
use std::time::Duration;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

#[test]
fn link_close_uses_exact_original_stamp() {
    let stamp = LinkStamp {
        runtime_epoch: 1,
        slot_epoch: 2,
        attachment: Some(3),
    };
    assert!(link_stamp_matches(stamp, stamp));
    assert!(!link_stamp_matches(
        LinkStamp {
            runtime_epoch: 2,
            ..stamp
        },
        stamp
    ));
    assert!(!link_stamp_matches(
        LinkStamp {
            slot_epoch: 3,
            ..stamp
        },
        stamp
    ));
    assert!(!link_stamp_matches(
        LinkStamp {
            attachment: Some(4),
            ..stamp
        },
        stamp
    ));
    assert!(link_stamp_matches(
        LinkStamp {
            attachment: None,
            ..stamp
        },
        stamp
    ));
    assert!(mutation_link_precedes(Some(AttachmentDomain::Agent), 9, 10));
    assert!(!mutation_link_precedes(
        Some(AttachmentDomain::Agent),
        10,
        10
    ));
    assert!(!mutation_link_precedes(
        Some(AttachmentDomain::Sandbox),
        9,
        10
    ));
    assert!(!mutation_link_precedes(None, 9, 10));
}

#[test]
fn status_keeps_its_original_http_lane() {
    assert_eq!(hosted_status_lane(true), NativeHttpLane::Status);
    assert_eq!(hosted_status_lane(false), NativeHttpLane::Control);
}

#[test]
fn attachment_and_recovery_keep_original_authority() {
    assert!(retained_attachment_authorized(1, true));
    assert!(!retained_attachment_authorized(0, true));
    assert!(!retained_attachment_authorized(1, false));
    assert!(capacity_recovery_prompt_confirmed(false, false));
    assert!(capacity_recovery_prompt_confirmed(true, true));
    assert!(!capacity_recovery_prompt_confirmed(true, false));
    assert!(hosted_attached_conversation(Some("original"), "original"));
    assert!(!hosted_attached_conversation(Some("other"), "original"));
    assert!(!hosted_attached_conversation(None, "original"));
}

#[test]
fn file_read_requires_all_binding_fields() {
    for (handle, pod, sandbox, digest, expected) in [
        (Some("handle"), true, Some("sandbox"), Some("digest"), true),
        (Some("other"), true, Some("sandbox"), Some("digest"), false),
        (
            Some("handle"),
            false,
            Some("sandbox"),
            Some("digest"),
            false,
        ),
        (Some("handle"), true, Some("other"), Some("digest"), false),
        (Some("handle"), true, Some("sandbox"), Some("other"), false),
    ] {
        assert_eq!(
            hosted_bound_file_matches(handle, "handle", pod, sandbox, "sandbox", digest, "digest"),
            expected
        );
    }
}

#[tokio::test]
async fn prepared_native_stream_does_not_reopen() {
    let (client, server) = tokio::io::duplex(4096);
    let request = "ws://runtime.example/agent".into_client_request().unwrap();
    let server = tokio::spawn(tokio_tungstenite::accept_async(server));
    let reopen = std::future::poll_fn(
        |_| -> std::task::Poll<Result<tokio::io::DuplexStream, ()>> {
            panic!("prepared stream must not reopen")
        },
    );
    let client =
        connect_native_conversation(request, Some(client), reopen, 4096, Duration::from_secs(2))
            .await;
    assert!(client.is_ok());
    assert!(server.await.unwrap().is_ok());
}

#[tokio::test]
async fn provider_connection_preserves_the_handshake_error() {
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let request = format!("ws://{}/agent", listener.local_addr().unwrap())
        .into_client_request()
        .unwrap();
    let server = tokio::spawn(async move {
        let (mut connection, _) = listener.accept().await.unwrap();
        tokio::io::AsyncWriteExt::write_all(
            &mut connection,
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n",
        )
        .await
        .unwrap();
    });
    let result = connect_provider_conversation(request, 4096, Duration::from_secs(2)).await;
    assert!(matches!(
        result,
        Err(ConversationConnectError::Handshake(_))
    ));
    server.await.unwrap();
}
