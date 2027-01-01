use super::*;
use crate::hosted::live::{
    subscriptions::HostedSubscriptionBinding, HostedSubscriptionCredential,
    HostedSubscriptionSource,
};
use crate::{ConversationSendOutcome, RuntimeCredential, TurnStopReason};

#[derive(Default)]
struct Source {
    revoked: AtomicBool,
    checks: AtomicUsize,
}

#[async_trait::async_trait]
impl HostedSubscriptionSource for Source {
    async fn credential(
        &self,
        sandbox: &str,
        runtime: &crate::RuntimeHandle,
        agent: &crate::AgentSlot,
        force: bool,
        previous: Option<&str>,
    ) -> crate::Result<HostedSubscriptionCredential> {
        assert_eq!(sandbox, "sandbox");
        assert_eq!(runtime, &identity().runtime);
        assert_eq!(agent, &identity().slot);
        assert!(!force);
        assert!(previous.is_none());
        self.checks.fetch_add(1, Ordering::SeqCst);
        if self.revoked.load(Ordering::SeqCst) {
            return Err(AdapterError::AccessRevoked);
        }
        Ok(HostedSubscriptionCredential::Connected {
            access_token: RuntimeCredential::new("synthetic".to_owned()),
            account_id: "account".into(),
            plan_type: None,
        })
    }
}

async fn rejoin(
    source: Arc<Source>,
    client: Socket,
    authority: Arc<TestAuthority>,
    updates: mpsc::Sender<ConversationUpdate>,
) -> crate::Result<OpenedBridge> {
    let subscription = HostedSubscriptionBinding {
        source,
        sandbox_id: "sandbox".into(),
        runtime: identity().runtime,
        agent: identity().slot,
    };
    let opening = Bridge::open_with_relay_policy(
        client,
        "agent-1",
        "/workspace".into(),
        (
            settings(Some("read-only"), true),
            Some(subscription),
            (true, None),
        ),
        Some("retained".into()),
        Some(crate::PromptIdentity::new("retained", 19, 158)),
        updates,
    );
    tokio::time::timeout(
        Duration::from_secs(2),
        scope(
            authority,
            with_hosted_attachment_identity(identity(), opening),
        ),
    )
    .await
    .expect("native login cannot reply until persisted receipts free journal space")
}

#[tokio::test]
async fn revoked_subscription_cannot_publish_the_retained_prefix_or_authenticate() {
    let (client, mut server) = socket_pair().await;
    let authority = TestAuthority::new(7);
    replay_ready(&mut server, &authority, 41).await;
    retained(&mut server, 41, chunk()).await;
    let source = Arc::new(Source::default());
    source.revoked.store(true, Ordering::SeqCst);
    let (updates, mut receiver) = mpsc::channel(1);
    let result = rejoin(source.clone(), client, authority, updates).await;
    assert!(matches!(result, Err(AdapterError::AccessRevoked)));
    assert_eq!(source.checks.load(Ordering::SeqCst), 1);
    assert!(receiver.try_recv().is_err());
    assert!(!matches!(server.next().await, Some(Ok(Message::Binary(_)))));
}

#[tokio::test]
async fn subscription_recovery_holds_new_work_until_native_login_but_allows_stop() {
    // A retained v4 runtime already owns these prompt IDs for "retained", generation 19.
    // Deriving both ends with the current adapter would hide a change in replay identity.
    const PRIOR: &str =
        "cma-prompt-v1-037444251d6ae85790b07eff9df2667877d71f469bab7c42cff9169f49cea02b";
    const ACTIVE: &str =
        "cma-prompt-v1-b6eeec110d78dbb8a68ba5adf548117a178fc6a20ce6e0672c99bc22de38a28b";
    const NEXT: &str =
        "cma-prompt-v1-ffffe46ce09d45d9e0cf0d579c3b91bf63b41fe281256cd6156b92be99f29aff";

    for refused in [false, true] {
        let (client, mut server) = socket_pair().await;
        let authority = TestAuthority::new(7);
        replay_ready(&mut server, &authority, 42).await;
        let source = Arc::new(Source::default());
        let (updates, mut receiver) = mpsc::channel(1);
        let mut opened = rejoin(source.clone(), client, authority, updates)
            .await
            .unwrap();
        assert_eq!(source.checks.load(Ordering::SeqCst), 1);
        let login = receive_json(&mut server).await;
        assert_eq!(login["method"], "cma/codex/authenticate");
        opened
            .channel
            .input
            .send(ConversationInput::Cancel)
            .await
            .unwrap();
        assert_eq!(
            receive_json(&mut server).await,
            serde_json::json!({
                "jsonrpc":"2.0", "method":"session/cancel", "params":{"sessionId":"retained"}
            })
        );
        for (cursor, turn, id, reason, expected) in [
            (41, 157, PRIOR, "end_turn", TurnStopReason::EndTurn),
            (42, 158, ACTIVE, "cancelled", TurnStopReason::Cancelled),
        ] {
            let prompt = crate::PromptIdentity::new("retained", 19, turn);
            retained(
                &mut server,
                cursor,
                serde_json::json!({
                    "jsonrpc":"2.0","id":id,"result":{"stopReason":reason}
                }),
            )
            .await;
            let (receipt, update) = next_update(&mut receiver).await;
            assert!(matches!(update.as_deref(), Some(
                ConversationUpdate::TurnEndedForPrompt { prompt_id, response }
            ) if prompt_id == &prompt && response.stop_reason == expected));
            assert_eq!(receipt.source.cursor, cursor);
            receipt.acknowledge().await.unwrap();
            ack(&mut server, cursor).await;
        }
        // Only the recorder's acknowledged prefix made room for this RPC.
        retained(
            &mut server,
            43,
            serde_json::json!({
                "jsonrpc":"2.0", "id":"credentials", "method":"cma/codex/credentials",
                "params":{"forceRefresh":false,"previousAccountId":null}
            }),
        )
        .await;
        let answer = receive_json(&mut server).await;
        assert_eq!(answer["id"], "credentials");
        assert_eq!(answer["result"]["tokens"]["chatgptAccountId"], "account");
        assert_eq!(source.checks.load(Ordering::SeqCst), 2);
        let (request, update) = next_update(&mut receiver).await;
        assert!(update.is_none());
        request.acknowledge().await.unwrap();
        ack(&mut server, 43).await;
        let successor = crate::PromptIdentity::new("retained", 19, 159);
        let input = opened.channel.input.clone();
        let sending = input.send_classified(ConversationInput::RecoverablePrompt {
            prompt_id: successor.clone(),
            content: vec![ContentBlock::from("next")],
        });
        tokio::pin!(sending);
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(20)) => {}
            _ = &mut sending => panic!("input resolved before native login"),
            frame = server.next() => panic!("input reached native before login: {frame:?}"),
        }
        let response = if refused {
            serde_json::json!({"jsonrpc":"2.0","id":login["id"],"error":{"code":-32001,"message":"login refused"}})
        } else {
            serde_json::json!({"jsonrpc":"2.0","id":login["id"],"result":{}})
        };
        retained(&mut server, 44, response).await;
        if refused {
            assert!(matches!(
                sending.await,
                ConversationSendOutcome::PreWriteFailure(_)
            ));
            tokio::time::timeout(Duration::from_secs(2), &mut opened.reader)
                .await
                .expect("failed login must retire the stale reader")
                .unwrap();
            opened.relay.abort();
            assert!(
                tokio::time::timeout(Duration::from_millis(20), server.next())
                    .await
                    .is_err()
            );
            continue;
        }
        assert!(matches!(
            sending.await,
            ConversationSendOutcome::WriteConfirmed
        ));
        assert_eq!(
            receive_json(&mut server).await,
            serde_json::json!({
                "jsonrpc":"2.0", "id":NEXT, "method":"session/prompt",
                "params":{"sessionId":"retained","prompt":[{"type":"text","text":"next"}]}
            })
        );
        let (receipt, update) = next_update(&mut receiver).await;
        assert!(update.is_none());
        receipt.acknowledge().await.unwrap();
        ack(&mut server, 44).await;
        retained(
            &mut server,
            45,
            serde_json::json!({"jsonrpc":"2.0","id":NEXT,"result":{"stopReason":"end_turn"}}),
        )
        .await;
        let (receipt, update) = next_update(&mut receiver).await;
        assert!(matches!(update.as_deref(), Some(
            ConversationUpdate::TurnEndedForPrompt { prompt_id, response }
        ) if prompt_id == &successor && response.stop_reason == TurnStopReason::EndTurn));
        assert_eq!(receipt.source.native_conversation_id, "retained");
        assert_eq!(receipt.source.cursor, 45);
        receipt.acknowledge().await.unwrap();
        ack(&mut server, 45).await;
        stop(opened).await;
    }
}

#[tokio::test]
async fn login_delay_cannot_deliver_expired_input_or_block_a_later_stop() {
    let (client, mut server) = socket_pair().await;
    let authority = TestAuthority::new(7);
    replay_ready(&mut server, &authority, 40).await;
    let (updates, mut receiver) = mpsc::channel(1);
    let opened = rejoin(Arc::new(Source::default()), client, authority, updates)
        .await
        .unwrap();
    let login = receive_json(&mut server).await;
    let input = &opened.channel.input;
    tokio::time::pause();
    let outcome = input
        .send_classified(ConversationInput::Prompt(vec![ContentBlock::from(
            "expired",
        )]))
        .await;
    tokio::time::resume();
    assert!(matches!(
        outcome,
        ConversationSendOutcome::PreWriteFailure(AdapterError::InputAuthorityUnavailable(_))
    ));
    input.send(ConversationInput::Cancel).await.unwrap();
    assert_eq!(receive_json(&mut server).await["method"], "session/cancel");
    retained(
        &mut server,
        41,
        serde_json::json!({"jsonrpc":"2.0","id":login["id"],"result":{}}),
    )
    .await;
    let (receipt, _) = next_update(&mut receiver).await;
    receipt.acknowledge().await.unwrap();
    ack(&mut server, 41).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(20), server.next())
            .await
            .is_err()
    );
    stop(opened).await;
}
