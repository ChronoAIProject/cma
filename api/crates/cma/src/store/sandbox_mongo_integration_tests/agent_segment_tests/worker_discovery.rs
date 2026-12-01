//! Actual gated adoption must not hide an Agent from restart discovery.
use super::retained_assessment::{fixture, ready_source};
use super::*;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};

pub(super) async fn finish_legacy_connection(store: &MongoSandboxStore, agent: Agent) -> Agent {
    let collection = &store.agents;
    let row = collection
        .find_one(
            doc! {"_id": agent.id.as_str(), "revision": i64::try_from(agent.revision).unwrap()},
        )
        .await
        .unwrap()
        .unwrap();
    let current = crate::store::agents::read_agent(&row).unwrap();
    assert_eq!(current.status, AgentStatus::Ready);
    let lease = current.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(lease.op_fence, current.operation_fence());
    assert!(!current.work.is_settled());
    assert!(current.work.ready_at.as_str() <= NOW);

    let mut agent = current.clone();
    agent.work.settle(NOW.into());
    agent.updated_at = NOW.into();
    agent.revision += 1;
    let mut finished = crate::store::agents::agent_replacement_fields(&agent).unwrap();
    crate::store::agent_log_integrity::carry_integrity_for_revision(
        &row,
        &current,
        &agent,
        &mut finished,
    )
    .unwrap();
    finished.insert(
        "op_lease",
        doc! {"op_fence": i64::try_from(lease.op_fence).unwrap()},
    );
    // The retained fixture already has the open evidence. Settle its exact
    // startup envelope without adding another ConversationOpened event.
    let result = collection
        .update_one(
            doc! {
                "_id": agent.id.as_str(),
                "revision": i64::try_from(current.revision).unwrap(),
                "op_lease": row.get_document("op_lease").unwrap(),
            },
            doc! {"$set": finished},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    let ready = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(ready, agent);
    assert!(ready.work.is_settled());
    ready
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn live_discovery_pages_legacy_and_adopted_agents_without_rewriting_them() {
    let (client, name, store, adopted) = fixture("discovery_adopted").await;
    let legacy =
        finish_legacy_connection(&store, ready_source(&store, "discovery_legacy").await).await;
    store
        .agents
        .update_one(
            doc! {"_id": adopted.id.as_str()},
            doc! {"$set": {"agent_command_admission_fence": 17_i64}},
        )
        .await
        .unwrap();
    let original = store
        .agents
        .find_one(doc! {"_id": adopted.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store
            .agent_command_admission_generation(&adopted.id)
            .await
            .unwrap(),
        Some(17)
    );
    assert_eq!(
        store
            .agent_command_admission_generation(&legacy.id)
            .await
            .unwrap(),
        Some(0)
    );
    assert_eq!(
        store
            .agent_command_admission_generation(&AgentId("absent-discovery-agent".into()))
            .await
            .unwrap(),
        None
    );
    let legacy_original = store
        .agents
        .find_one(doc! {"_id": legacy.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let mut cursor = None;
    let mut seen = Vec::new();
    loop {
        let page = store
            .live_agent_connections(&PageRequest::new(1, cursor).unwrap())
            .await
            .unwrap();
        assert_eq!(page.items.len(), 1);
        let candidate = &page.items[0];
        // Storage format must not grant recovery while ordinary connection
        // publication is still pending. A completed legacy connection is idle.
        if candidate.agent_id == adopted.id {
            assert!(!candidate.recovery_eligible);
            assert_eq!(candidate.revision, adopted.revision);
            assert_eq!(candidate.sandbox_id, adopted.sandbox_id);
        } else {
            assert_eq!(candidate.agent_id, legacy.id);
            assert!(candidate.recovery_eligible);
            assert_eq!(candidate.revision, legacy.revision);
            assert_eq!(candidate.sandbox_id, legacy.sandbox_id);
        }
        assert_eq!(candidate.runtime_generation, 1);
        seen.push(candidate.agent_id.clone());
        assert!(seen.len() <= 2, "discovery must advance its cursor");
        let Some(next) = page.next else { break };
        cursor = Some(next);
    }
    let mut expected = vec![adopted.id.clone(), legacy.id.clone()];
    expected.sort();
    assert_eq!(seen, expected);
    assert_eq!(
        store
            .agents
            .find_one(doc! {"_id": adopted.id.as_str()})
            .await
            .unwrap()
            .unwrap(),
        original
    );
    assert_eq!(
        store
            .agents
            .find_one(doc! {"_id": legacy.id.as_str()})
            .await
            .unwrap()
            .unwrap(),
        legacy_original
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn discovery_and_generation_hint_refuse_a_malformed_segmented_envelope() {
    let (client, name, store, agent) = fixture("discovery_corrupt").await;
    store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str()},
            doc! {"$set": {"agent_log_incarnation": "invalid"}},
        )
        .await
        .unwrap();
    let original = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        store.agent_command_admission_generation(&agent.id).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert!(matches!(
        store
            .live_agent_connections(&PageRequest::new(1, None).unwrap())
            .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert_eq!(
        store
            .agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap(),
        original
    );
    client.database(&name).drop().await.unwrap();
}
