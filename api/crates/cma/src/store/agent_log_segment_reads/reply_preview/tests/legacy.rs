use super::*;

async fn install_legacy(store: &MongoSandboxStore, text: &str) -> Agent {
    let mut agent = fixtures::agent();
    agent.conversation.conversation_id = Some("preview-native".into());
    agent.conversation.runtime_generation = Some(1);
    agent.conversation.last_seq = 70;
    agent.status = AgentStatus::Ready;
    let mut kinds = initial(&agent);
    kinds.push(message("Earlier reply"));
    kinds.push(AgentLogKind::TurnCompleted { turn_sequence: 3 });
    kinds.resize_with(43, mode);
    kinds.push(AgentLogKind::TurnStarted {
        turn_sequence: 44,
        origin_key: None,
        model: None,
    });
    kinds.push(AgentLogKind::OwnerMessage {
        content: "Follow-up".into(),
    });
    kinds.resize_with(60, mode);
    kinds.push(message(text));
    kinds.push(message(" \n\u{202e} "));
    kinds.push(AgentLogKind::TurnCompleted { turn_sequence: 44 });
    kinds.resize_with(70, mode);
    let entries = kinds
        .into_iter()
        .enumerate()
        .map(|(offset, kind)| {
            crate::store::agent_log_codec::log_document(&AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: offset as u64 + 1,
                appended_at: NOW.into(),
                kind,
            })
            .unwrap()
        })
        .collect::<Vec<_>>();
    store.agent_log.insert_many(entries).await.unwrap();
    store
        .agents
        .insert_one(crate::store::agents::agent_document(&agent).unwrap())
        .await
        .unwrap();
    agent
}

fn mode() -> AgentLogKind {
    AgentLogKind::ModeChanged {
        mode: "code".into(),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_retained_reply_at_sequence_61_is_available_without_opening_index() {
    let (store, db, trace) = store().await;
    let opening_indexes = crate::store::migrations::opening_index::inspect(&db)
        .await
        .unwrap();
    assert_eq!(opening_indexes.len(), 1);
    let agent = install_legacy(&store, "  The retained\n reply 🦀 ").await;
    let store = store
        .prepare_bounded_admission(std::slice::from_ref(&agent.id))
        .await
        .unwrap();

    trace.reset();
    let result = store.agent_log_reply_preview(&agent).await.unwrap();
    assert_eq!(
        result,
        AgentReplyPreview::Ready {
            source_through_seq: 70,
            reply: AssistantReplyPreview {
                text: "The retained reply 🦀".into(),
                truncated: false,
                message_sequence: 61,
                turn_sequence: 44,
                appended_at: NOW.into(),
            },
        },
    );
    let (bytes, writes, source, _) = trace.finish();
    assert_eq!(writes, 0);
    assert_eq!(source, 73);
    assert!(bytes < 256 * 1024);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_preview_refuses_a_gap_after_the_candidate() {
    let (store, db, trace) = store().await;
    let agent = install_legacy(&store, "Retained reply").await;
    store
        .agent_log
        .delete_one(doc! {"agent_id": agent.id.as_str(), "seq": 69_i64})
        .await
        .unwrap();
    trace.reset();
    assert!(matches!(
        store.agent_log_reply_preview(&agent).await,
        Err(SandboxStoreError::SequenceConflict)
    ));
    assert_eq!(trace.finish().1, 0);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_preview_refuses_over_budget_before_downloading_the_reply() {
    let (store, db, trace) = store().await;
    let agent = install_legacy(
        &store,
        &"x".repeat(capture::preview_budget::MAX_SOURCE_BYTES),
    )
    .await;
    trace.reset();
    assert_eq!(
        store.agent_log_reply_preview(&agent).await.unwrap(),
        AgentReplyPreview::Unavailable
    );
    let (bytes, writes, _, _) = trace.finish();
    assert_eq!(writes, 0);
    assert!(bytes < 256 * 1024);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_preview_checks_the_row_limit_before_reading_log_rows() {
    let (store, db, trace) = store().await;
    let mut agent = fixtures::agent();
    agent.conversation.last_seq = 129;
    store
        .agents
        .insert_one(crate::store::agents::agent_document(&agent).unwrap())
        .await
        .unwrap();
    trace.reset();
    assert_eq!(
        store.agent_log_reply_preview(&agent).await.unwrap(),
        AgentReplyPreview::Unavailable
    );
    let (_, writes, source, commands) = trace.finish();
    assert_eq!((writes, source, commands), (0, 0, 1));
    db.drop().await.unwrap();
}
