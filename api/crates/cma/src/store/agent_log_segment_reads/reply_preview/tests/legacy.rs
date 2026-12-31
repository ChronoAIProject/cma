use super::*;

async fn install_legacy(store: &MongoSandboxStore, text: &str) -> Agent {
    install_history(store, text, 44, 61, 70, false).await
}

async fn install_history(
    store: &MongoSandboxStore,
    text: &str,
    start: u64,
    message_seq: u64,
    head: u64,
    tagged: bool,
) -> Agent {
    let mut agent = fixtures::agent();
    agent.conversation.conversation_id = Some("preview-native".into());
    agent.conversation.runtime_generation = Some(1);
    agent.conversation.last_seq = head;
    agent.status = AgentStatus::Ready;
    let mut kinds = initial(&agent);
    kinds.push(message("Earlier reply"));
    if head > 128 {
        kinds.resize_with(start as usize - 4, mode);
    }
    kinds.push(AgentLogKind::TurnCompleted { turn_sequence: 3 });
    kinds.resize_with(start as usize - 1, mode);
    kinds.push(AgentLogKind::TurnStarted {
        turn_sequence: start,
        origin_key: None,
        model: None,
    });
    kinds.push(AgentLogKind::OwnerMessage {
        content: "Follow-up".into(),
    });
    kinds.resize_with(message_seq as usize - 1, mode);
    kinds.push(message(text));
    kinds.push(message(" \n\u{202e} "));
    kinds.push(AgentLogKind::TurnCompleted {
        turn_sequence: start,
    });
    kinds.resize_with(head as usize, mode);
    let mut active = None;
    let entries = kinds
        .into_iter()
        .enumerate()
        .map(|(offset, kind)| {
            let entry = AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: offset as u64 + 1,
                appended_at: NOW.into(),
                kind,
            };
            if tagged {
                cma_core_store::agent_log_codec::turn_log_document(&entry, &mut active)
            } else {
                cma_core_store::agent_log_codec::log_document(&entry)
            }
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
    for head in [70, 723] {
        let (store, db, trace) = store().await;
        let agent = install_history(
            &store,
            &"x".repeat(cma_core_store::agent_log_segments::preview_budget::MAX_SOURCE_BYTES),
            head - 26,
            head - 9,
            head,
            false,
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
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn long_legacy_reply_preserves_original_message_in_both_envelope_formats() {
    for tagged in [false, true] {
        let (store, db, trace) = store().await;
        let agent = install_history(&store, "  recent\nreply 🦀 ", 675, 695, 723, tagged).await;
        trace.reset();
        let preview = store.agent_log_reply_preview(&agent).await.unwrap();
        assert_eq!(
            preview,
            AgentReplyPreview::Ready {
                source_through_seq: 723,
                reply: AssistantReplyPreview {
                    text: "recent reply 🦀".into(),
                    truncated: false,
                    message_sequence: 695,
                    turn_sequence: 675,
                    appended_at: NOW.into()
                },
            }
        );
        let (bytes, writes, rows, _) = trace.finish();
        assert_eq!(writes, 0);
        assert!(rows <= 128, "{rows}");
        assert!(bytes < 256 * 1024);
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn long_legacy_source_requires_visible_turn_start_and_never_substitutes_an_older_reply() {
    let (store, db, trace) = store().await;
    let agent = install_history(&store, "candidate", 560, 695, 723, false).await;
    trace.reset();
    assert_eq!(
        store.agent_log_reply_preview(&agent).await.unwrap(),
        AgentReplyPreview::Unavailable
    );
    let (_, writes, rows, _) = trace.finish();
    assert_eq!(writes, 0);
    assert!(rows <= 128);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn long_legacy_gap_after_reply_and_mismatched_turn_are_errors() {
    for gap in [true, false] {
        let (store, db, trace) = store().await;
        let agent = install_history(&store, "candidate", 675, 695, 723, false).await;
        if gap {
            store
                .agent_log
                .delete_one(doc! {"agent_id":agent.id.as_str(),"seq":710_i64})
                .await
                .unwrap();
        } else {
            store
                .agent_log
                .update_one(
                    doc! {"agent_id":agent.id.as_str(),"seq":697_i64},
                    doc! {"$set":{"record.kind.turn_sequence":670_i64}},
                )
                .await
                .unwrap();
        }
        trace.reset();
        assert!(store.agent_log_reply_preview(&agent).await.is_err());
        assert_eq!(trace.finish().1, 0);
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn long_legacy_head_without_source_rows_is_corrupt() {
    let (store, db, trace) = store().await;
    let mut agent = fixtures::agent();
    agent.conversation.last_seq = 129;
    store
        .agents
        .insert_one(crate::store::agents::agent_document(&agent).unwrap())
        .await
        .unwrap();
    trace.reset();
    assert!(matches!(
        store.agent_log_reply_preview(&agent).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(trace.finish().1, 0);
    db.drop().await.unwrap();
}
