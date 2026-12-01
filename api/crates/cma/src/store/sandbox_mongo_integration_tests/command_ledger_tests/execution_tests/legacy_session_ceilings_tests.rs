//! Retained creation inputs share the terminal capacity refusal boundary.
use super::super::ceilings_tests::configure;
use super::*;
use layer2_core::admission::AdmissionCeilings;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn legacy_first_message_capacity_refusal_is_terminal_without_dispatch_or_replay() {
    let (client, name) = database("legacy_session_capacity").await;
    let (store, mut agent, _, execution, _, sends) = composed(&client, &name).await;
    let revision = agent.revision;
    agent.conversation.first_message =
        Some(FirstMessageRecord::new("creation-capacity", "Begin", NOW).unwrap());
    let lease = ActiveOpLease::successor(
        agent.operation_lease(),
        "creation-capacity".into(),
        MajorOpKind::Turn,
        "legacy-capacity-worker".into(),
        mongodb::bson::DateTime::now().timestamp_millis(),
    )
    .unwrap();
    agent.hydrate_operation_lease(Some(lease.clone()));
    agent.revision += 1;
    let mut fields = crate::store::agents::agent_replacement_fields(&agent).unwrap();
    fields.insert(
        "op_lease",
        mongodb::bson::serialize_to_document(&lease).unwrap(),
    );
    let saved = store
        .agents
        .update_one(
            doc! { "_id": agent.id.as_str(), "revision": i64::try_from(revision).unwrap() },
            doc! { "$set": fields },
        )
        .await
        .unwrap();
    assert_eq!(saved.matched_count, 1);
    configure(
        &store,
        AdmissionCeilings {
            active_sessions: Some(0),
            ..Default::default()
        },
    )
    .await;
    let authority = AgentWorkAuthority::new(lease.owner_member, lease.op_fence).unwrap();
    let outcome = execution
        .operations
        .dispatch_queued_first_message(&agent.id, authority.clone())
        .await
        .unwrap();
    let FirstMessageDispatchOutcome::Accepted(refused) = outcome else {
        panic!("capacity must finish the retained input");
    };
    assert_eq!(refused.state, FirstMessageDelivery::Failed);
    assert_eq!(
        refused.failure.as_ref().unwrap().code,
        "session_capacity_unavailable"
    );
    assert!(!refused.failure.as_ref().unwrap().retryable);
    assert_eq!(refused.turn_sequence, None);
    assert_eq!(sends.load(Ordering::SeqCst), 0);
    let retained = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(retained.status, AgentStatus::Ready);
    assert!(retained.conversation.active_turn.is_none());
    configure(&store, AdmissionCeilings::default()).await;
    assert_eq!(
        execution
            .operations
            .dispatch_queued_first_message(&agent.id, authority)
            .await
            .unwrap(),
        FirstMessageDispatchOutcome::Accepted(refused)
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(retained));
    assert_eq!(sends.load(Ordering::SeqCst), 0);
    client.database(&name).drop().await.unwrap();
}
