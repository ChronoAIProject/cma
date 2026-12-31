use super::*;
use crate::agent_ownership::{
    test_support::MemoryOwnershipStore, MaintenancePolicy, Member, OwnershipStore,
    DEFAULT_MAX_OWNED_AGENTS, PROTOCOL_VERSION,
};
use cma_types::AgentId;
use std::sync::{Arc, Mutex as Record};
use tokio::sync::Notify;

#[tokio::test(start_paused = true)]
async fn contained_drain_withdraws_and_joins_before_lifecycle_and_receiver_release() {
    let store = Arc::new(MemoryOwnershipStore::at_fixed_time(1));
    let coordinator = OwnershipCoordinator::register_with_policy(
        store.clone(),
        Member {
            instance_id: "manager".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://manager.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
        },
        false,
        MaintenancePolicy::ContainFailures,
    )
    .await
    .unwrap();
    let agent = AgentId("drain-agent".into());
    let owner = coordinator.acquire(&agent).await.unwrap().unwrap();
    let calls = Arc::new(Record::new(Vec::new()));
    let stop = Arc::new(Notify::new());
    let task = Mutex::new(Some(tokio::spawn({
        let calls = calls.clone();
        let stop = stop.clone();
        async move {
            stop.notified().await;
            calls.lock().unwrap().push("joined supervisor");
            Ok(())
        }
    })));
    let outcome = OnceLock::new();
    let episode = OnceLock::new();
    let until = Instant::now() + Duration::from_secs(8);
    drain_with_membership(
        DrainState {
            coordinator: &coordinator,
            episode: &episode,
            supervisor: DrainSupervisor {
                task: &task,
                outcome: &outcome,
            },
        },
        until,
        DrainMembership::Live(DrainCause::PreStop),
        || {
            calls.lock().unwrap().push("closed admission");
            coordinator.stop_admission();
            stop.notify_one();
        },
        |observed_until| {
            let (calls, store, agent) = (&calls, &store, &agent);
            async move {
                assert_eq!(observed_until, until);
                let membership = store.membership().await.unwrap();
                assert!(membership.members.iter().any(|member| member.draining));
                assert!(store.owner(agent).await.unwrap().is_some());
                calls.lock().unwrap().push("drained lifecycle");
                Ok(())
            }
        },
        |_| async { panic!("contained drain must use its own receiver path") },
        |token| {
            assert_eq!(token, &owner.token);
            calls.lock().unwrap().push("detached receiver");
        },
    )
    .await
    .unwrap();
    assert!(store.owner(&agent).await.unwrap().is_none());
    assert!(task.lock().await.is_none());
    assert_eq!(outcome.get(), Some(&Ok(())));
    assert_eq!(
        *calls.lock().unwrap(),
        ["closed admission", "joined supervisor", "drained lifecycle", "detached receiver"]
    );
}
