use super::*;
use crate::hosted::live::acp::tests::open_idle_fixture;
use futures_util::{poll, StreamExt};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn cancelling_replacement_cannot_orphan_either_registered_socket() {
    exercise_replacement(true).await;
}

#[tokio::test]
async fn a_stalled_old_socket_cannot_hold_the_new_channel_indefinitely() {
    exercise_replacement(false).await;
}

async fn exercise_replacement(cancel: bool) {
    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        "http://localhost",
        "fixture",
    ))
    .unwrap();
    let key = (RuntimeHandle::new("runtime"), AgentSlot::new("agent"));
    let (updates, _receive) = tokio::sync::mpsc::channel(4);
    let (old, mut old_socket) = open_idle_fixture(key.1.as_str(), updates.clone()).await;
    let (new, mut new_socket) = open_idle_fixture(key.1.as_str(), updates).await;
    let bridge = old.bridge.clone();
    let _old_channel = transport
        .register_link(key.clone(), (0, 0), old, None)
        .await
        .unwrap();

    // Hold retirement after it marks the old bridge retired but before it closes the socket.
    let blocked = bridge.blocked.lock().await;
    let epochs = transport.open_epochs(&key).await;
    let mut replacing = Box::pin(transport.register_link(key.clone(), epochs, new, None));
    assert!(poll!(&mut replacing).is_pending());
    let id = transport.state.lock().await.links[&key].id;
    if cancel {
        drop(replacing);
        drop(blocked);
        assert!(matches!(
            timeout(Duration::from_secs(2), old_socket.next())
                .await
                .unwrap(),
            Some(Ok(Message::Close(_)))
        ));
    } else {
        tokio::time::pause();
        let channel = timeout(Duration::from_secs(3), replacing)
            .await
            .expect("retiring the old socket blocked its replacement")
            .unwrap();
        tokio::time::resume();
        drop(blocked);
        channel
            .input
            .send(crate::ConversationInput::Cancel)
            .await
            .unwrap();
        let frame = timeout(Duration::from_secs(2), new_socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let Message::Binary(frame) = frame else {
            panic!("expected a conversation frame");
        };
        assert_eq!(frame[0], crate::hosted::live::acp::LANE_CONVERSATION);
        let request: serde_json::Value = serde_json::from_slice(&frame[1..]).unwrap();
        assert_eq!(request["method"], "session/cancel");
    }
    assert_eq!(transport.state.lock().await.links[&key].id, id);
    drop(new_socket);
    timeout(Duration::from_secs(2), async {
        while transport.state.lock().await.links.contains_key(&key) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("replacement reader ended without removing its registered link");
}
