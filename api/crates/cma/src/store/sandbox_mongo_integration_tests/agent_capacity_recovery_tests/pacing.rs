use super::*;
use crate::store::agent_failure_pacing::{ConnectionRetryAdmission, ConnectionRetryRefusal};
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::store::AgentConnectionRecoveryCandidate;
use std::{
    collections::BTreeSet,
    time::{Duration, SystemTime},
};

const PARENT: ConnectionRetryRefusal = ConnectionRetryRefusal::ParentNotReady;
pub(super) const FIELD: &str = "retained_connection_retry_v1";

mod segmented;

fn instant(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(NOW).unwrap() + seconds)
}

fn stamp(seconds: u64) -> String {
    layer2_core::rfc3339_at(instant(seconds))
}

pub(super) async fn settle_fixture(store: &MongoSandboxStore, mut agent: Agent) -> Agent {
    agent.work.settle(agent.work.ready_at.clone());
    agent.revision += 1;
    replace_agent_fixture(store, &agent).await;
    store.get_agent(&agent.id).await.unwrap().unwrap()
}

fn candidate(agent: &Agent) -> AgentConnectionRecoveryCandidate {
    let candidate = AgentConnectionRecoveryCandidate::from_agent(agent).unwrap();
    assert!(candidate.recovery_eligible);
    candidate
}

async fn failure(
    store: &MongoSandboxStore,
    agent: &Agent,
    seconds: u64,
    class: ConnectionRetryRefusal,
) {
    let at = instant(seconds);
    let ConnectionRetryAdmission::Due(observed) = store
        .admit_connection_retry(&candidate(agent), at)
        .await
        .unwrap()
    else {
        panic!("retained connection retry must be due at {seconds}");
    };
    assert!(store
        .record_connection_retry(&observed, class, at, Duration::from_secs(30))
        .await
        .unwrap());
    assert!(!store
        .record_connection_retry(&observed, class, at, Duration::from_secs(30))
        .await
        .unwrap());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn parent_pacing_survives_restart_wakes_progress_and_preserves_inputs() {
    let (client, name) = database("capacity_parent_pacing").await;
    let mut store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let original = settle_fixture(&store, ready_conversation_fixture(&store, "parent").await).await;
    for at in [0, 30, 90, 210, 450] {
        failure(&store, &original, at, PARENT).await;
    }
    store = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert!(matches!(
        store
            .admit_connection_retry(&candidate(&original), instant(480))
            .await
            .unwrap(),
        ConnectionRetryAdmission::Held
    ));
    let row = store
        .agents
        .find_one(doc! {"_id": original.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_document(FIELD).unwrap().get_str("until").unwrap(),
        stamp(750)
    );
    assert!(!row.get_document("record").unwrap().contains_key(FIELD));
    assert_eq!(
        store.get_agent(&original.id).await.unwrap(),
        Some(original.clone())
    );
    assert!(store
        .agent_log(&original.id, original.conversation.last_seq, 10)
        .await
        .unwrap()
        .is_empty());
    store
        .sandboxes
        .update_one(
            doc! {"_id": original.sandbox_id.as_str()},
            doc! {"$inc": {"revision": 1_i64, "record.revision": 1_i64}},
        )
        .await
        .unwrap();
    failure(&store, &original, 481, PARENT).await;
    let row = store
        .agents
        .find_one(doc! {"_id": original.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_document(FIELD).unwrap().get_str("until").unwrap(),
        stamp(511)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn parent_pacing_class_changes_reset_and_owner_stop_wakes() {
    let (client, name) = database("capacity_parent_stop").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = settle_fixture(&store, ready_conversation_fixture(&store, "stop").await).await;
    let runtime = ConnectionRetryRefusal::RuntimeUnavailable;
    failure(&store, &agent, 0, runtime).await;
    failure(&store, &agent, 30, runtime).await;
    failure(&store, &agent, 90, PARENT).await;
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_document(FIELD).unwrap().get_str("until").unwrap(),
        stamp(120)
    );
    failure(&store, &agent, 120, PARENT).await;
    assert!(matches!(
        store
            .admit_connection_retry(&candidate(&agent), instant(121))
            .await
            .unwrap(),
        ConnectionRetryAdmission::Held
    ));
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&current),
            reason: AgentStopReason::Owner,
            requested_at: stamp(121),
        })
        .await
        .unwrap();
    let shard_id = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let buckets = [shard_id];
    let scope = WorkScope {
        member_instance_id: "worker",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    assert_eq!(
        store
            .due_scoped_agent_controls(&scope, instant(121), 1, &BTreeSet::new())
            .await
            .unwrap(),
        vec![ScopedCandidate {
            id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            shard_id,
            placement_revision: scope.placement_revision,
        }]
    );
    assert!(matches!(
        store
            .admit_connection_retry(&candidate(&agent), instant(121))
            .await
            .unwrap(),
        ConnectionRetryAdmission::Superseded
    ));
    let stopped = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(stopped.requested_stop_reason, Some(AgentStopReason::Owner));
    assert_eq!(stopped.status, AgentStatus::Stopping);
    let admitted = stopped
        .operation_lease()
        .expect("numbered Stop must retain custody");
    assert_eq!(
        admitted.op_kind,
        layer2_core::sandbox::lifecycle::MajorOpKind::StopAgent
    );
    assert_eq!(admitted.op_fence, stopped.operation_fence());
    client.database(&name).drop().await.unwrap();
}
