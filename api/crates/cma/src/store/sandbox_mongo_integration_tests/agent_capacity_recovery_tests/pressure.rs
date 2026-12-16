use super::*;
use crate::store::agent_log_segments::{schema, writer_gate, HEADS, SEGMENTS};
use crate::store::sandbox_mongo_integration_tests::capacity_fixtures::{
    fill_normal_capacity, fingerprint,
};
use layer2_core::sandbox::{AgentMessageAssembly, AgentUpdateRecorder, DurableAgentUpdateRecorder};
use layer3_adapter::{ConversationUpdate, SessionUpdate, ToolCallUpdate, ToolCallUpdateFields};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn percentage_rollout_preserves_short_history_and_rolls_full_conversation() {
    for bytes in [false, true] {
        let (client, name) = database("conversation_rollover").await;
        let db = client.database(&name);
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        schema::migrate(&db).await.unwrap();
        crate::store::migrations::agent_log_source_keys::prepare_for_test(&db).await;
        let mut session = client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        writer_gate::replace(
            &db,
            writer_gate::GateName::Segments,
            0,
            writer_gate::Policy {
                enabled: true,
                cohort_seed: "bounded-writes".into(),
                basis_points: 10_000,
                ..Default::default()
            },
            &mut session,
        )
        .await
        .unwrap();
        session.commit_transaction().await.unwrap();
        let ready = ready_conversation_fixture(&store, "conversation-rollover").await;
        let store = Arc::new(store.with_segment_adoption_enabled(true));
        let turn = begin_stored_conversation_turn(&store, ready).await;
        store.commit_agent_conversation(turn.clone()).await.unwrap();
        let heads = db.collection::<Document>(HEADS);
        let seals = db.collection::<Document>(SEGMENTS);
        assert_eq!(heads.count_documents(doc! {}).await.unwrap(), 0);
        let full = fill_normal_capacity(&store, turn.agent, bytes).await;
        let through = full.conversation.last_seq;
        let before = fingerprint(&store, &full.id, through).await;
        let recorder = DurableAgentUpdateRecorder::new(store.clone());
        let mut assembly = AgentMessageAssembly::default();
        for offset in 1..=2 {
            let update =
                ConversationUpdate::Said(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                    format!("call-{offset}"),
                    ToolCallUpdateFields::new().title("Calculation"),
                )));
            let outcome = recorder
                .record_update(&full.id, 1, &mut assembly, &update, MINUTE.into())
                .await
                .unwrap();
            assert!(!outcome.turn_closed);
            assert_eq!(outcome.appended.len(), 1);
            assert_eq!(outcome.appended[0].seq, through + offset);
        }
        assert_eq!(heads.count_documents(doc! {}).await.unwrap(), 1);
        assert_eq!(seals.count_documents(doc! {}).await.unwrap(), 1);
        let after = store.get_agent(&full.id).await.unwrap().unwrap();
        assert_eq!(after.status, AgentStatus::Working);
        assert_eq!(after.failure, None);
        assert_eq!(
            after.conversation.active_turn,
            full.conversation.active_turn
        );
        assert_eq!(after.conversation.last_seq, through + 2);
        assert_eq!(fingerprint(&store, &full.id, through).await, before);
        let history = store.agent_log(&full.id, through - 1, 3).await.unwrap();
        assert_eq!(
            history.iter().map(|entry| entry.seq).collect::<Vec<_>>(),
            [through, through + 1, through + 2]
        );
        db.drop().await.unwrap();
    }
}
