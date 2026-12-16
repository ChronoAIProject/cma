use super::*;
use crate::store::agent_capacity_recovery::RecoveryService;
use crate::store::agent_conversation_store::checkpoint::FIELD;
use crate::store::agent_log_segments::writer_admission;
use crate::store::sandbox_mongo_integration_tests::capacity_fixtures::{
    fill_normal_capacity, fingerprint,
};
use layer2_core::sandbox::agent_capacity_recovery::{
    ports::{CommitOutcome, RecoveryError},
    service::CapacityRecoveryFeatures,
    state::{RecoveryPhase, RecoveryRequest},
};
use layer2_core::sandbox::{AgentMessageAssembly, AgentUpdateRecorder, DurableAgentUpdateRecorder};
use layer3_adapter::{
    ConversationUpdate, RuntimeOutputReceipt, RuntimeOutputSource, SessionUpdate, ToolCallUpdate,
    ToolCallUpdateFields,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn conversation_capacity_admission_preserves_settled_history() {
    let (client, name) = database("capacity_conversation").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let ready = ready_conversation_fixture(&store, "capacity-conversation").await;
    let turn = begin_stored_conversation_turn(&store, ready).await;
    store.commit_agent_conversation(turn.clone()).await.unwrap();
    let full = fill_normal_capacity(&store, turn.agent, false).await;

    // Let the recorder spend the failure reserve and write its private checkpoint.
    let refused = ConversationUpdate::Said(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
        "refused-tool",
        ToolCallUpdateFields::new().title("Completed calculation"),
    )));
    let (acks, _acknowledged) = tokio::sync::mpsc::channel(1);
    let update = ConversationUpdate::RuntimeOutput {
        receipt: RuntimeOutputReceipt::new(
            RuntimeOutputSource {
                stream_id: uuid::Uuid::new_v4().to_string(),
                cursor: 1,
                native_conversation_id: full.conversation.conversation_id.clone().unwrap(),
                payload_sha256: "a".repeat(64),
            },
            acks,
        ),
        update: Some(Box::new(refused).into()),
    };
    let outcome = DurableAgentUpdateRecorder::new(store.clone())
        .record_update(
            &full.id,
            1,
            &mut AgentMessageAssembly::default(),
            &update,
            MINUTE.into(),
        )
        .await
        .unwrap();
    let failed = store.get_agent(&full.id).await.unwrap().unwrap();
    let checkpoint = store
        .agent_message_checkpoint(&failed.id)
        .await
        .unwrap()
        .unwrap();
    let tail = store
        .agent_log(&failed.id, full.conversation.last_seq, 3)
        .await
        .unwrap();
    assert_eq!(failed.status, AgentStatus::Failed);
    assert_eq!(failed.conversation.last_seq, full.conversation.last_seq + 2);
    assert_eq!(tail.len(), 2);
    assert!(checkpoint.matches(&failed));
    assert!(outcome.turn_closed);
    assert_eq!(checkpoint.outcome, outcome);
    assert_eq!(outcome.appended, tail);
    assert!(matches!(
        &tail[0].kind,
        AgentLogKind::TurnFailed { turn_sequence, failure }
            if Some(*turn_sequence) == full.conversation.active_turn
                && failure.class == "agent_log_capacity_exceeded"
                && Some(failure) == failed.failure.as_ref()
    ));
    assert_eq!(
        tail[1].kind,
        AgentLogKind::StatusChanged {
            from: AgentStatus::Working,
            to: AgentStatus::Failed,
        }
    );
    assert!(tail
        .iter()
        .all(|entry| entry.appended_at == failed.updated_at));
    let history = fingerprint(&store, &failed.id, failed.conversation.last_seq).await;

    fixture::enable_recovery(&store, &failed).await;
    let service = RecoveryService::new((*store).clone(), transactions::access(&store))
        .with_features(CapacityRecoveryFeatures { enabled: true });
    let caller = Caller::new(
        failed.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let request = RecoveryRequest {
        agent_id: failed.id.clone(),
        creation_key: failed.creation_key.clone(),
        creation_fingerprint: failed.creation_fingerprint.clone(),
        failure_seq: failed.conversation.last_seq,
        requested_at: layer2_core::now_rfc3339(),
    };
    // The public log alone cannot authorize a conversation settlement.
    let filter = doc! {"_id": failed.id.as_str()};
    let original = store
        .agents
        .find_one_and_update(filter.clone(), doc! {"$unset": {FIELD: ""}})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        service.admit(&caller, &request).await,
        Err(RecoveryError::Conflict)
    );
    assert_eq!(
        store.get_agent(&failed.id).await.unwrap().as_ref(),
        Some(&failed)
    );
    assert!(client
        .database(&name)
        .collection::<Document>(writer_admission::COLLECTION)
        .find_one(doc! {"publication_key": request.key().unwrap()})
        .await
        .unwrap()
        .is_none());
    store
        .agents
        .update_one(filter, doc! {"$set": {FIELD: original[FIELD].clone()}})
        .await
        .unwrap();
    let CommitOutcome::Recorded(work) = service.admit(&caller, &request).await.unwrap() else {
        panic!("conversation capacity recovery admission must commit")
    };
    assert_eq!(work.phase, RecoveryPhase::Admitted);
    assert_eq!(work.request, request);
    let admitted = store.get_agent(&failed.id).await.unwrap().unwrap();
    assert_eq!(admitted.conversation, failed.conversation);
    assert_eq!(admitted.failure, failed.failure);
    assert_eq!(
        store.agent_message_checkpoint(&failed.id).await.unwrap(),
        Some(checkpoint)
    );
    assert_eq!(
        fingerprint(&store, &failed.id, failed.conversation.last_seq).await,
        history
    );
    client.database(&name).drop().await.unwrap();
}
