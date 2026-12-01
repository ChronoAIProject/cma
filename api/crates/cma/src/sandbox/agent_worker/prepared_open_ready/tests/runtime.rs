use super::*;
use crate::sandbox::agent_worker_tests::first_message_contention_tests::scoped_startup::Fixture;
use mongodb::bson::{doc, Document};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_uses_one_fresh_inspection_and_real_handshake_through_connection() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let fixture = Fixture::new(mongodb::Client::with_uri_str(uri).await.unwrap()).await;
    let agent = fixture.admit("retained-open-handshake", None).await;
    let lease = fixture.admitted_lease(&agent.id).await;
    let key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    fixture.run_startup(&agent.id).await;
    let ready = fixture.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.work.is_settled());
    assert!(ready.operation_lease().is_none());
    let snapshot = fixture.runtime_snapshot().await;
    let slot = layer3_adapter::AgentSlot::new(ready.id.as_str());
    let conversation = snapshot.agents[&slot].to_string();
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(conversation.as_str())
    );

    let authority = fixture.authority(&ready).await;
    let target = LiveAgentTarget {
        agent_id: ready.id.clone(),
        conversation_id: conversation,
        runtime_generation: ready.conversation.runtime_generation.unwrap(),
    };
    fixture.detach(&authority);
    assert!(!fixture.is_attached(&target));
    let inspections = fixture.runtime_status_calls().await;
    let opens = fixture.open_calls();
    assert_eq!(opens, 1);
    assert_eq!(fixture.reconcile_connections().await, 1);
    assert_eq!(fixture.runtime_status_calls().await, inspections + 1);
    assert_eq!(fixture.open_calls(), opens);
    assert!(fixture.is_attached(&target));
    assert_eq!(fixture.stored(&ready.id).await, ready);

    let row = fixture
        .database
        .collection::<Document>("agents")
        .find_one(doc! { "_id": ready.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    let retained = row.get_document("runtime_attachment").unwrap();
    assert_eq!(retained.get_str("rt_op_id").unwrap(), key.as_str());
    assert_eq!(
        retained.get_str("conversation_id").unwrap(),
        target.conversation_id
    );
    fixture.database.drop().await.unwrap();
}
