use super::*;
use crate::store::agent_failure_pacing::{ConnectionRetryAdmission, ConnectionRetryRefusal};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::sandbox_mongo_integration_tests::ready_conversation_fixture;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentLogStore, AgentStore, SandboxStore,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::Bson;
use std::time::SystemTime;

const NOW: &str = "2026-11-05T00:00:00Z";

async fn seed_retained_attachment(store: &MongoSandboxStore, agent: &Agent) {
    let mut sandbox = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let runtime = sandbox.runtime.as_mut().unwrap();
    let boot_id = runtime
        .boot_id
        .get_or_insert_with(|| "a".repeat(32))
        .clone();
    let runtime_id = runtime.runtime_id.clone();
    let provision_generation = i64::try_from(runtime.provision_generation.unwrap()).unwrap();
    let prior_revision = sandbox.revision;
    sandbox.revision += 1;
    store.save_sandbox(prior_revision, sandbox).await.unwrap();
    let written = store.agents.update_one(
        doc! {"_id": agent.id.as_str(), "revision": i64::try_from(agent.revision).unwrap()},
        doc! {"$set": {"runtime_attachment": {
            "version": 1_i64,
            "runtime_id": runtime_id,
            "provision_generation": provision_generation,
            "boot_id": boot_id,
            "rt_op_id": "b".repeat(64),
            "authority_fence": 7_i64,
            "conversation_id": agent.conversation.conversation_id.as_deref().unwrap(),
            "conversation_generation": i64::try_from(agent.conversation.runtime_generation.unwrap()).unwrap(),
            "stream_id": Bson::Null,
        }}},
    ).await.unwrap();
    assert_eq!(written.modified_count, 1);
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn same_manager_resumes_retained_durable_work_under_a_strictly_newer_epoch() {
    for pacing in [false, true] {
        let (client, name, off) = database().await;
        let mut agent = ready_conversation_fixture(&off, "contained-durable-work").await;
        let original_conversation = agent.conversation.clone();
        let original_history = off.agent_log(&agent.id, 0, 10).await.unwrap();
        assert!(!original_history.is_empty());
        let revision = agent.revision;
        agent.work.settle(agent.updated_at.clone());
        agent.revision += 1;
        off.save_agent(revision, agent.clone()).await.unwrap();
        seed_retained_attachment(&off, &agent).await;
        let candidate = AgentConnectionRecoveryCandidate::from_agent(&agent).unwrap();
        let now = SystemTime::UNIX_EPOCH
            + Duration::from_secs(layer2_core::seconds_from_rfc3339(NOW).unwrap());
        let delay = Duration::from_secs(5);
        let mut store = off.enable_agent_ownership("member-a".into()).await.unwrap();
        let ownership = store.agent_ownership.as_ref().unwrap().clone();
        let a = manager(ownership.clone(), "member-a", pacing, 2).await;
        let b = manager(ownership.clone(), "member-b", pacing, 2).await;
        let membership = ownership.membership().await.unwrap();
        let preferred =
            crate::agent_manager::shard_router::preferred_member(&agent.sandbox_id, &membership)
                .unwrap()
                .unwrap()
                .instance_id
                .clone();
        let coordinator = if a.instance_id == preferred { &a } else { &b };
        let peer = if a.instance_id == preferred { &b } else { &a };
        store.agent_manager_instance = Some(preferred);
        let old = coordinator.acquire(&agent.id).await.unwrap().unwrap();
        let original = store
            .read_runtime_attachment(&old.token, None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(original.agent, agent);
        old.run(async {
            let ConnectionRetryAdmission::Due(observed) =
                store.admit_connection_retry(&candidate, now).await.unwrap()
            else {
                panic!("the retained attachment should be due");
            };
            assert!(observed.parents_ready);
            assert!(store
                .record_connection_retry(
                    &observed,
                    ConnectionRetryRefusal::RuntimeUnavailable,
                    now,
                    delay
                )
                .await
                .unwrap());
        })
        .await
        .unwrap();
        let receiver = Receiver::install(&old);
        assert_eq!(coordinator.retirement_background(&old).await.unwrap(), None);
        assert!(peer.acquire(&agent.id).await.unwrap().is_none());
        ownership
            .owners
            .update_one(
                doc! {"_id": agent.id.as_str()},
                doc! {"$set": {"expires_at": mongodb::bson::DateTime::from_millis(0)}},
            )
            .await
            .unwrap();
        let next = tokio::time::timeout(Duration::from_secs(6), async {
            loop {
                coordinator.maintain().await.unwrap();
                peer.maintain().await.unwrap();
                if let Some(next) = coordinator.acquire(&agent.id).await.unwrap() {
                    break next;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap();
        assert!(next.token.epoch > old.token.epoch);
        assert_eq!(receiver.calls.load(Ordering::Acquire), 1);
        assert!(store
            .read_runtime_attachment(&old.token, None)
            .await
            .unwrap()
            .is_none());
        let retained = store
            .read_runtime_attachment(&next.token, None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retained.attachment, original.attachment);
        assert_eq!(retained.attachment.authority_fence, 7);
        assert_eq!(
            retained.agent.operation_lease(),
            original.agent.operation_lease()
        );
        let ConnectionRetryAdmission::Due(expired) = store
            .admit_connection_retry(&candidate, now + delay)
            .await
            .unwrap()
        else {
            panic!("the retry should remain available to the successor");
        };
        assert!(old
            .run(store.clear_connection_retry(&expired))
            .await
            .is_err());
        next.run(async {
            assert!(matches!(
                store.admit_connection_retry(&candidate, now).await.unwrap(),
                ConnectionRetryAdmission::Held
            ));
            assert!(store.clear_connection_retry(&expired).await.unwrap());
            let ConnectionRetryAdmission::Due(cleared) =
                store.admit_connection_retry(&candidate, now).await.unwrap()
            else {
                panic!("the recovered owner should clear the retained retry");
            };
            assert!(!store.clear_connection_retry(&cleared).await.unwrap());
        })
        .await
        .unwrap();
        let observed = store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(observed, agent);
        assert_eq!(observed.conversation, original_conversation);
        assert_eq!(
            store.agent_log(&agent.id, 0, 10).await.unwrap(),
            original_history
        );
        for manager in [a, b] {
            let until = Instant::now() + Duration::from_secs(3);
            manager.prepare_drain(until).await.unwrap();
            for authority in manager.owned().await {
                manager
                    .drain_authority_until(&authority, until)
                    .await
                    .unwrap();
            }
            manager.abort_operations_until(until).await.unwrap();
        }
        client.database(&name).drop().await.unwrap();
    }
}
