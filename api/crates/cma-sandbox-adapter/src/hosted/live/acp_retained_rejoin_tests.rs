use super::*;
use crate::hosted::live::{with_hosted_attachment_identity, HostedAttachmentIdentity};
use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority};

#[path = "acp_retained_subscription_tests.rs"]
mod subscription_tests;

#[tokio::test]
async fn busy_pinned_rejoin_drains_a_full_journal_before_the_next_native_reply() {
    for terminal_in_prefix in [false, true] {
        pinned_rejoin(terminal_in_prefix).await;
    }
}

fn identity() -> HostedAttachmentIdentity {
    HostedAttachmentIdentity {
        runtime: crate::RuntimeHandle::new("runtime-1"),
        slot: crate::AgentSlot::new("agent-1"),
        authority_fence: 1,
        boot_id: "a".repeat(32),
        rt_op_id: "b".repeat(64),
        conversation_id: crate::ConversationId::new("retained"),
        stream_id: Some(stream_id()),
    }
}

async fn replay_ready(server: &mut ServerSocket, authority: &TestAuthority, through: u64) {
    server
        .send(Message::Text(
            serde_json::json!({
                "t":"ready", "wireVersion":1, "lanes":["ctl","conv"], "agentId":"agent-1",
                "outputAcknowledgement":{"version":1, "streamId":stream_id()},
                "managerOwnership":{"protocol":1, "owner":authority.owner()},
                "reattachedOutput":{
                    "boundary":{
                        "stream_id":stream_id(), "acknowledged_through":40,
                        "first_retained":41, "observed_through":through,
                    },
                    "acknowledgedPayloadSha256":"c".repeat(64),
                }
            })
            .to_string(),
        ))
        .await
        .unwrap();
}

async fn pinned_rejoin(terminal_in_prefix: bool) {
    let (client, mut server) = socket_pair().await;
    let authority = TestAuthority::new(7);
    replay_ready(&mut server, &authority, 341).await;
    let prompt = crate::PromptIdentity::new("retained", 19, 158);
    // All native replies share stdout. A full journal cannot append any more
    // until at least one receipt in this prefix is durably acknowledged.
    let terminal = serde_json::json!({
        "jsonrpc":"2.0", "id":prompt.as_str(), "result":{"stopReason":"end_turn"}
    });
    let replay = terminal.clone();
    let backlog = tokio::spawn(async move {
        for cursor in 41..341 {
            retained(&mut server, cursor, chunk()).await;
        }
        let last = if terminal_in_prefix { replay } else { chunk() };
        retained(&mut server, 341, last).await;
        server
    });
    let (updates, mut receiver) = mpsc::channel(256);
    let mut configured = settings(Some("read-only"), false);
    configured.access_tool = Some(super::super::access_tool_tests::binding(Some("retained")));
    configured.open_completion = Some(crate::hosted::live::HostedOpenCompletionProtocol::V1);
    let opened = tokio::time::timeout(
        Duration::from_secs(2),
        scope(
            authority,
            with_hosted_attachment_identity(
                identity(),
                Bridge::open_with_relay_policy(
                    client,
                    "agent-1",
                    "/workspace".into(),
                    (configured, None, (true, None)),
                    Some("retained".into()),
                    Some(prompt.clone()),
                    updates,
                ),
            ),
        ),
    )
    .await
    .expect("rejoin must return the channel without waiting for a new native reply")
    .unwrap();
    let mut server = backlog.await.unwrap();
    let first_terminal = if terminal_in_prefix { 341 } else { 342 };
    assert!(
        tokio::time::timeout(Duration::from_millis(20), server.next())
            .await
            .is_err()
    );
    for cursor in 41..=first_terminal + 1 {
        if cursor > 341 {
            retained(&mut server, cursor, terminal.clone()).await;
        }
        let (receipt, update) = next_update(&mut receiver).await;
        assert_eq!(receipt.source.cursor, cursor);
        assert_eq!(receipt.source.native_conversation_id, "retained");
        if cursor < first_terminal {
            assert!(matches!(
                update.as_deref(),
                Some(ConversationUpdate::WithoutPromptEvidence(_))
            ));
        } else if cursor == first_terminal {
            assert!(matches!(update.as_deref(), Some(
                ConversationUpdate::TurnEndedForPrompt { prompt_id, .. }
            ) if prompt_id == &prompt));
        } else {
            assert!(update.is_none());
        }
        receipt.acknowledge().await.unwrap();
        ack(&mut server, cursor).await;
    }
    stop(opened).await;
}

#[tokio::test]
async fn busy_pinned_rejoin_rejects_wrong_stream_revocation_and_unconfirmed_tools() {
    use super::super::access_tool_tests::binding;
    for case in ["stream", "revoked", "tool", "rebind"] {
        let (client, mut server) = socket_pair().await;
        let authority = TestAuthority::new(7);
        replay_ready(&mut server, &authority, 341).await;
        let mut identity = identity();
        let mut configured = settings(Some("read-only"), false);
        match case {
            "stream" => identity.stream_id = Some(uuid::Uuid::from_u128(18)),
            "revoked" => authority.revoke(),
            "tool" => configured.access_tool = Some(binding(Some("other"))),
            "rebind" => {
                configured.access_tool = Some(
                    binding(None)
                        .with_prepared_conversation("retained")
                        .unwrap(),
                )
            }
            _ => unreachable!(),
        }
        let (updates, mut receiver) = mpsc::channel(1);
        let opening = Bridge::open_with_relay_policy(
            client,
            "agent-1",
            "/workspace".into(),
            (configured, None, (true, None)),
            Some("retained".into()),
            Some(crate::PromptIdentity::new("retained", 19, 158)),
            updates,
        );
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            scope(
                authority,
                with_hosted_attachment_identity(identity, opening),
            ),
        )
        .await
        .unwrap();
        assert!(matches!(result, Err(AdapterError::Rejected(_))), "{case}");
        assert!(receiver.try_recv().is_err());
        assert!(!matches!(server.next().await, Some(Ok(Message::Binary(_)))));
    }
}

#[tokio::test]
async fn next_prompt_after_pinned_rejoin_requires_the_confirmed_permission() {
    for accepted in [false, true] {
        exercise_next_prompt_permission(accepted, Duration::ZERO).await;
    }
}

/// The time for writing a prompt begins when the prompt is written, and not
/// with the permission that has to be confirmed before it.
#[tokio::test]
async fn a_late_permission_reply_does_not_make_the_next_prompt_unclear() {
    exercise_next_prompt_permission(true, Duration::from_millis(2_500)).await;
}

async fn exercise_next_prompt_permission(accepted: bool, reply_after: Duration) {
    use serde_json::json;
    let (client, mut server) = socket_pair().await;
    let authority = TestAuthority::new(7);
    replay_ready(&mut server, &authority, 41).await;
    let original = crate::PromptIdentity::new("retained", 19, 158);
    let next = crate::PromptIdentity::new("retained", 19, 159);
    let (updates, mut receiver) = mpsc::channel(8);
    let mut config = settings(Some("agent-full-access"), false);
    config.retained_settings = Some(cma_sandbox_contract::RetainedAgentSettings::permission_only(
        crate::PermissionLevel::Guarded,
    ));
    config.access_tool = Some(super::super::access_tool_tests::binding(Some("retained")));
    config.open_completion = Some(crate::hosted::live::HostedOpenCompletionProtocol::V1);
    let opening = Bridge::open_with_relay_policy(
        client,
        "agent-1",
        "/workspace".into(),
        (config, None, (true, None)),
        Some("retained".into()),
        Some(original.clone()),
        updates,
    );
    let opened = tokio::time::timeout(
        Duration::from_secs(2),
        scope(
            authority,
            with_hosted_attachment_identity(identity(), opening),
        ),
    )
    .await
    .expect("the recovered prompt needs its recorder before any new RPC")
    .unwrap();

    retained(
        &mut server,
        41,
        json!({"jsonrpc":"2.0","id":original.as_str(),"result":{"stopReason":"end_turn"}}),
    )
    .await;
    let (receipt, effect) = next_update(&mut receiver).await;
    assert!(matches!(
        effect.as_deref(),
        Some(ConversationUpdate::TurnEndedForPrompt { prompt_id, .. }) if prompt_id == &original
    ));
    receipt.acknowledge().await.unwrap();
    ack(&mut server, 41).await;

    let input = opened
        .channel
        .input
        .send_classified(ConversationInput::RecoverablePrompt {
            content: vec![ContentBlock::from("next input")],
            prompt_id: next.clone(),
        });
    let serve = async {
        let mode = receive_json(&mut server).await;
        assert_eq!(mode["method"], "session/set_mode");
        assert_eq!(
            mode["params"],
            json!({"sessionId":"retained","modeId":"read-only"})
        );
        let mut reply = json!({"jsonrpc":"2.0","id":mode["id"]});
        if accepted {
            reply["result"] = json!({});
        }
        tokio::time::sleep(reply_after).await;
        retained(&mut server, 42, reply).await;
    };
    let (result, ()) = tokio::join!(input, serve);
    if accepted {
        assert!(
            matches!(result, crate::ConversationSendOutcome::WriteConfirmed),
            "{result:?}"
        );
        let prompt = receive_json(&mut server).await;
        assert_eq!(prompt["method"], "session/prompt");
        assert_eq!(prompt["id"], next.as_str());
    } else {
        assert!(matches!(
            result,
            crate::ConversationSendOutcome::PreWriteFailure(AdapterError::PromptNotWritten(_))
        ));
    }
    let (receipt, effect) = next_update(&mut receiver).await;
    assert!(effect.is_none());
    receipt.acknowledge().await.unwrap();
    ack(&mut server, 42).await;
    stop(opened).await;
}
