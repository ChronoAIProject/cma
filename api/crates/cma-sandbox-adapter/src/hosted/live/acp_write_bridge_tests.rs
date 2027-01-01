use futures_util::StreamExt as _;

use super::*;
use crate::hosted::live::acp::tests::open_idle_fixture;
use serde_json::json;

#[tokio::test]
async fn legacy_writer_sends_original_conversation_lane_and_bytes() {
    let (updates, _received) = tokio::sync::mpsc::channel(4);
    let (opened, mut server) = open_idle_fixture("agent-1", updates).await;
    opened
        .bridge
        .send(&json!({"method":"fixture/send"}))
        .await
        .unwrap();
    let frame = server.next().await.unwrap().unwrap();
    let Message::Binary(bytes) = frame else {
        panic!("expected a binary ACP frame");
    };
    assert_eq!(bytes.as_slice(), b"\x02{\"method\":\"fixture/send\"}");
    opened.bridge.retire().await;
}

#[tokio::test]
async fn retired_writer_preserves_the_original_typed_refusals() {
    let frame = json!({"method":"fixture/send"});
    for finish in [false, true] {
        let (updates, _received) = tokio::sync::mpsc::channel(4);
        let (opened, mut server) = open_idle_fixture("agent-1", updates).await;
        let _pending = opened
            .bridge
            .pending
            .lock()
            .await
            .register("fixture-rpc", false)
            .unwrap();
        opened.bridge.blocked.lock().await.insert(
            "fixture-permission".into(),
            Blocked {
                call: json!({"id":"fixture-permission"}),
                options: Vec::new(),
                owns_prompt_waiter: false,
            },
        );
        assert!(!opened.bridge.pending.lock().await.is_empty());
        assert!(!opened.bridge.blocked.lock().await.is_empty());
        if finish {
            opened.bridge.finish().await;
        } else {
            opened.bridge.retire().await;
            opened.bridge.retire().await;
        }
        assert_eq!(
            opened.bridge.send_frame(&frame, true).await,
            Err(AdapterError::PromptNotWritten(
                "conversation link has retired".into()
            ))
        );
        assert_eq!(
            opened.bridge.send(&frame).await,
            Err(AdapterError::Unavailable(
                "conversation link has retired".into()
            ))
        );
        assert!(opened.bridge.pending.lock().await.is_empty());
        assert!(opened.bridge.blocked.lock().await.is_empty());
        if finish {
            assert!(
                tokio::time::timeout(Duration::from_millis(25), server.next())
                    .await
                    .is_err()
            );
        } else {
            assert!(matches!(
                tokio::time::timeout(Duration::from_secs(2), server.next()).await,
                Ok(Some(Ok(Message::Close(_))))
            ));
        }
    }
}
