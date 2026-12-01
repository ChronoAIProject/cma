use super::super::*;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::{AgentLogEntry, RecordedToolOutput};
use mongodb::bson::{doc, serialize_to_bson, Document};
use mongodb::Client;

mod cpu_profile;
mod direct_retry_tests;
mod exhausted_cleanup_tests;
mod ledger_hold_tests;
mod removal_retry_tests;
mod settlement_tests;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn full_history_worker_closes_and_deletes_with_original_runtime_effects() {
    cleanup_case(false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn byte_exhausted_worker_closes_and_deletes_with_original_runtime_effects() {
    cleanup_case(true).await;
}

async fn cleanup_case(bytes: bool) {
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::AgentWorkerStore;
    use layer3_adapter::hosted::HostedMutation;

    let (fixture, receiver) = super::super::ledger_hold_tests::scoped_receiver().await;
    let harness = &fixture.harness;
    let agent = harness.admit("worker-capacity-cleanup", vec![]).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let current = harness.stored(&agent.id).await;
    assert_eq!(current.status, AgentStatus::Ready);
    let ready =
        crate::store::fill_agent_capacity_fixture(harness.store.as_ref(), current, bytes).await;
    let started = std::time::Instant::now();
    let identity = ready.conversation.clone();
    let before = receiver.mutations().len();
    harness
        .store
        .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let stop = fixture.lease(&ready.id).await;
    assert_eq!(stop.op_kind, MajorOpKind::StopAgent);
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&ready.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert!(harness
        .store
        .has_owner_stop_receipt(&stopped)
        .await
        .unwrap());
    assert_eq!(
        stopped.conversation.conversation_id,
        identity.conversation_id
    );
    assert_eq!(
        stopped.conversation.runtime_generation,
        identity.runtime_generation
    );
    assert!(harness
        .registry
        .resolve(&Harness::<MongoSandboxStore>::target(&ready))
        .is_none());
    let slot = AgentSlot::new(ready.id.as_str());
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(snapshot.homes.contains_key(&slot));
    assert!(!snapshot.agents.contains_key(&slot));
    harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let delete = fixture.lease(&ready.id).await;
    assert_eq!(delete.op_kind, MajorOpKind::DeleteAgent);
    assert!(delete.op_fence > stop.op_fence);
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let deleted = harness.stored(&ready.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(!snapshot.homes.contains_key(&slot));
    assert!(!snapshot
        .worktrees
        .contains_key(&("project".into(), "wt-1".into())));
    let effects = receiver.mutations();
    let [HostedMutation::Stop(close), HostedMutation::PurgeSlot(purge)] = &effects[before..] else {
        panic!("expected one Stop followed by one slot purge")
    };
    assert_eq!(close.request.slot, slot);
    assert_eq!(purge.request.slot, slot);
    assert!(close.authority_fence >= stop.op_fence);
    assert!(purge.authority_fence >= delete.op_fence);
    assert!(deleted.conversation.last_seq > ready.conversation.last_seq);
    assert!(started.elapsed() < Duration::from_secs(120));
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let reopened = MongoSandboxStore::open(&client, fixture.database.name())
        .await
        .unwrap();
    assert_eq!(reopened.get_agent(&ready.id).await.unwrap(), Some(deleted));
    let tail = reopened
        .agent_log(&ready.id, ready.conversation.last_seq - 1, 20)
        .await
        .unwrap();
    assert!(
        matches!(&tail[0].kind, AgentLogKind::ToolOutputReported { output, .. } if !output.text.is_empty())
    );
    assert_eq!(tail.last().unwrap().kind, AgentLogKind::Deleted);
    assert_eq!(
        tail.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::Deleted))
            .count(),
        1
    );
    fixture.database.drop().await.unwrap();
}

async fn fixture() -> (Client, String, Harness<MongoSandboxStore>) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = Client::with_uri_str(&uri).await.unwrap();
    fixture_with_client(client).await
}

async fn fixture_with_client(client: Client) -> (Client, String, Harness<MongoSandboxStore>) {
    let database = format!("cma_worker_capacity_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let mut harness =
        Harness::with_store(store.clone(), Arc::new(EmptyAgentSkillResolver), 1).await;
    harness.now = SystemTime::now();
    // Exercise the production lease rather than the short default test lease.
    let config = AgentWorkerConfig::new("agent-worker", DEPLOYMENT_ID);
    assert_eq!(config.lease_duration, Duration::from_secs(18 * 60));
    harness.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: harness.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: harness.registry.clone(),
            updates: harness.updates.clone(),
            operations: AgentOperationService::new(store, harness.registry.clone()),
        },
        config,
    );
    (client, database, harness)
}

async fn fill_history(
    client: &Client,
    database: &str,
    harness: &Harness<MongoSandboxStore>,
    id: &AgentId,
) -> Agent {
    let current = harness.stored(id).await;
    let database = client.database(database);
    let entries: Vec<_> = (current.conversation.last_seq + 1..=10_000)
        .map(|seq| {
            let entry = AgentLogEntry {
                agent_id: id.clone(),
                seq,
                appended_at: current.updated_at.clone(),
                kind: AgentLogKind::ToolOutputReported {
                    call_id: "retained-worker-fixture".into(),
                    output: RecordedToolOutput {
                        text: "Retained worker capacity fixture output".into(),
                        truncated: false,
                    },
                },
            };
            doc! {"_id":format!("{id}:{seq:020}"), "document_schema_version":1_i64,
            "agent_id":id.as_str(), "seq":seq as i64, "record":serialize_to_bson(&entry).unwrap()}
        })
        .collect();
    database
        .collection::<Document>("agent_log")
        .insert_many(entries)
        .await
        .unwrap();
    let updated = database
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id":id.as_str(), "revision":current.revision as i64},
            doc! {"$set":{"last_seq":10_000_i64, "record.conversation.last_seq":10_000_i64}},
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    let ready = harness.stored(id).await;
    assert_eq!(ready.conversation.last_seq, 10_000);
    ready
}
