use super::*;
use crate::store::agent_failure_pacing::{ConnectionRetryAdmission, ConnectionRetryRefusal};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::sandbox_mongo_integration_tests::ready_conversation_fixture;
use layer2_core::sandbox::store::{AgentConnectionRecoveryCandidate, AgentLogStore, AgentStore};
use std::time::SystemTime;

const NOW: &str = "2026-11-05T00:00:00Z";

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn same_manager_resumes_retained_durable_work_under_a_strictly_newer_epoch() {
    for pacing in [false, true] {
        let (client, name, off) = database().await;
        let agent = ready_conversation_fixture(&off, "contained-durable-work").await;
        let original_conversation = agent.conversation.clone();
        let original_history = off.agent_log(&agent.id, 0, 10).await.unwrap();
        assert!(!original_history.is_empty());
        assert!(agent.work.is_settled());
        assert!(agent.operation_lease().is_none());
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
        assert!(original.attachment.authority_fence > 0);
        assert_eq!(original.attachment.authority_fence, agent.operation_fence());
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
        let ConnectionRetryAdmission::Due(original_expired) = old
            .run(store.admit_connection_retry(&candidate, now + delay))
            .await
            .unwrap()
            .unwrap()
        else {
            panic!("the exact original owner must capture the expired retry");
        };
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
        assert_eq!(retained.agent, original.agent);
        assert!(old
            .run(store.clear_connection_retry(&original_expired))
            .await
            .is_err());
        assert!(!store
            .clear_connection_retry(&original_expired)
            .await
            .unwrap());
        next.run(async {
            assert!(matches!(
                store.admit_connection_retry(&candidate, now).await.unwrap(),
                ConnectionRetryAdmission::PacedUntil(_)
            ));
            let ConnectionRetryAdmission::Due(expired) = store
                .admit_connection_retry(&candidate, now + delay)
                .await
                .unwrap()
            else {
                panic!("the retry should remain available to the successor");
            };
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
