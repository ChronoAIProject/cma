use layer2_core::agent_ownership::OwnershipCoordinator;
use layer2_core::sandbox::store::{AgentLogPublicationIdentity, AgentLogStore};
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind};
use mongodb::bson::{doc, serialize_to_document, Document};

use crate::store::{skill_result_test_support::enable_segments, MongoSandboxStore};

pub(super) async fn adopt(
    store: &MongoSandboxStore,
    agent: &Agent,
    coordinator: &OwnershipCoordinator,
) {
    enable_segments(store, agent).await;
    let authority = coordinator.local(&agent.id).await.unwrap();
    let identity = AgentLogPublicationIdentity {
        key: "restart-adoption".into(),
        appended_at: layer2_core::now_rfc3339(),
        fingerprint: [2; 32],
    };
    authority
        .run(store.append_agent_log_keyed(
            &agent.id,
            &identity,
            AgentLogKind::AvailableCommandsSet {
                commands: Vec::new(),
            },
        ))
        .await
        .unwrap()
        .unwrap();
}

pub(super) async fn retain_unfinished_turn(database: &mongodb::Database, stopped: &Agent) -> u64 {
    // Historical Stop writers could leave an open turn after the receiver stopped.
    // Keep the real Stop acknowledgement and give it that predecessor history.
    let turn = stopped.conversation.last_seq + 1;
    let history = database.collection::<Document>("agent_log");
    for (seq, kind) in [
        (
            turn,
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: turn,
                origin_key: None,
            },
        ),
        (
            turn + 1,
            AgentLogKind::OwnerMessage {
                content: "Retain this test turn".into(),
            },
        ),
    ] {
        let entry = AgentLogEntry {
            agent_id: stopped.id.clone(),
            seq,
            appended_at: stopped.stopped_at.clone().unwrap(),
            kind,
        };
        history
            .insert_one(doc! {
                "_id": format!("{}:{seq:020}", stopped.id),
                "document_schema_version": 1_i64, "agent_id": stopped.id.as_str(),
                "seq": i64::try_from(seq).unwrap(),
                "record": serialize_to_document(&entry).unwrap(),
            })
            .await
            .unwrap();
    }
    let end = i64::try_from(turn + 1).unwrap();
    let agents = database.collection::<Document>("agents");
    assert_eq!(
        agents.update_one(
            doc! {"_id": stopped.id.as_str(), "revision": i64::try_from(stopped.revision).unwrap()},
            doc! {
                "$set": {"last_seq": end, "record.conversation.last_seq": end,
                         "record.conversation.active_turn": i64::try_from(turn).unwrap()},
                "$unset": {"agent_log_integrity_v1": "", "agent_message_checkpoint": ""},
            },
        ).await.unwrap().matched_count,
        1
    );
    turn
}
