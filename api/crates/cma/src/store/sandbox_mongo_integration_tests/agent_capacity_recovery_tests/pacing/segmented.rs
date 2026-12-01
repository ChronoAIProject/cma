//! Observe retained connection candidates before and after keyed log adoption.
use super::*;
use crate::store::agent_log_segments::{schema, writer_gate};
use layer2_core::sandbox::store::AgentLogPublicationIdentity;

async fn adopt(store: &MongoSandboxStore, agent: &Agent) -> Agent {
    let db = store.client.database(&store.agents.namespace().db);
    schema::migrate(&db).await.unwrap();
    crate::store::migrations::agent_log_source_keys::prepare_for_test(&db).await;
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    writer_gate::replace(
        &db,
        writer_gate::GateName::Segments,
        0,
        writer_gate::Policy {
            enabled: true,
            agents: vec![agent.id.to_string()],
            ..Default::default()
        },
        &mut session,
    )
    .await
    .unwrap();
    session.commit_transaction().await.unwrap();
    store
        .append_agent_log_keyed(
            &agent.id,
            &AgentLogPublicationIdentity {
                key: "pacing-adoption".into(),
                fingerprint: [7; 32],
                appended_at: stamp(30),
            },
            AgentLogKind::ConversationGap { frames: 1 },
        )
        .await
        .unwrap();
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_i64("document_schema_version").unwrap(), 2);
    assert!(crate::store::agent_log_segments::read_format(&row)
        .unwrap()
        .is_some());
    store.get_agent(&agent.id).await.unwrap().unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn capacity_due_work_discovers_adopted_ordinary_and_paced_agents() {
    let (client, name) = database("capacity_due_segmented").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let legacy = settle_fixture(
        &store,
        ready_conversation_fixture(&store, "legacy-due").await,
    )
    .await;
    let original = settle_fixture(
        &store,
        fixture::ready_with_created(&store, "segmented-due").await,
    )
    .await;
    let adopted = adopt(&store, &original).await;
    let before = store
        .agents
        .find_one(doc! {"_id": adopted.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    failure(&store, &adopted, 30, PARENT).await;
    let mut after = store
        .agents
        .find_one(doc! {"_id": adopted.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.get_document(FIELD).unwrap().get_str("until").unwrap(),
        stamp(60)
    );
    after.remove(FIELD);
    assert_eq!(before, after);

    let buckets = [
        layer2_core::sandbox_shard_id(legacy.sandbox_id.as_str()),
        layer2_core::sandbox_shard_id(adopted.sandbox_id.as_str()),
    ];
    let scope = WorkScope {
        member_instance_id: "worker",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let mut expected = [candidate(&legacy), candidate(&adopted)];
    expected.sort_by(|a, b| a.agent_id.cmp(&b.agent_id));
    let first = store
        .live_agent_connections_in(&scope, None, 1)
        .await
        .unwrap();
    assert_eq!(first.candidates[0].id, expected[0]);
    assert_eq!(first.candidates.len(), 1);
    let cursor = first.next.expect("the second format remains discoverable");
    let second = store
        .live_agent_connections_in(&scope, Some(&cursor), 1)
        .await
        .unwrap();
    assert_eq!(second.candidates[0].id, expected[1]);
    assert_eq!(second.candidates.len(), 1);
    assert!(second.next.is_none());
    assert!(matches!(
        store
            .admit_connection_retry(&candidate(&legacy), instant(31))
            .await
            .unwrap(),
        ConnectionRetryAdmission::Due(_)
    ));
    assert!(matches!(
        store
            .admit_connection_retry(&candidate(&adopted), instant(31))
            .await
            .unwrap(),
        ConnectionRetryAdmission::Held
    ));

    // Parent progress wakes the future-paced arm before work_ready_at. The
    // unrelated v1 parent predicates still retain their original schema.
    store
        .sandboxes
        .update_one(
            doc! {"_id": adopted.sandbox_id.as_str()},
            doc! {"$inc": {"revision": 1_i64, "record.revision": 1_i64}},
        )
        .await
        .unwrap();
    let now = instant(31);
    let ConnectionRetryAdmission::Due(observed) = store
        .admit_connection_retry(&candidate(&adopted), now)
        .await
        .unwrap()
    else {
        panic!("a new parent revision must wake the held connection");
    };
    // Record the new parent revision so the final check tests expiry.
    assert!(store
        .record_connection_retry(&observed, PARENT, now, Duration::from_secs(30))
        .await
        .unwrap());
    assert_eq!(
        store.get_agent(&adopted.id).await.unwrap(),
        Some(adopted.clone())
    );

    // Expired pacing uses the ordinary arm. Neither discovery arm changes the
    // adopted envelope, aggregate, retained history or input receipts.
    let before = store
        .agents
        .find_one(doc! {"_id": adopted.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        store
            .admit_connection_retry(&candidate(&adopted), instant(60))
            .await
            .unwrap(),
        ConnectionRetryAdmission::Held
    ));
    assert!(matches!(
        store
            .admit_connection_retry(&candidate(&adopted), instant(61))
            .await
            .unwrap(),
        ConnectionRetryAdmission::Due(_)
    ));
    assert_eq!(
        store
            .agents
            .find_one(doc! {"_id": adopted.id.as_str()})
            .await
            .unwrap()
            .unwrap(),
        before
    );

    // A previously valid candidate grants no authority over a malformed row.
    store
        .agents
        .update_one(
            doc! {"_id": adopted.id.as_str()},
            doc! {"$set": {"agent_log_incarnation": "invalid"}},
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .admit_connection_retry(&candidate(&adopted), instant(61))
            .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    let corrupt = store
        .agents
        .find_one(doc! {"_id": adopted.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(corrupt.get_i64("document_schema_version").unwrap(), 2);
    assert_eq!(corrupt.get("record"), before.get("record"));
    client.database(&name).drop().await.unwrap();
}
