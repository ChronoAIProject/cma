use super::*;
use crate::agent_ownership::coordination::{
    containment_test_support::{manager, Store},
    PROTOCOL_VERSION,
};
use std::sync::{atomic::Ordering, Arc};

/// One acquisition whose caller has gone while the store still works on it.
async fn abandon(coordinator: &Arc<OwnershipCoordinator>, store: &Store, id: &AgentId) {
    let caller = tokio::spawn({
        let (coordinator, id) = (coordinator.clone(), id.clone());
        async move { coordinator.acquire(&id).await }
    });
    store.entered.notified().await;
    caller.abort();
    assert!(caller.await.err().unwrap().is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn a_poll_settles_an_abandoned_grant_only_while_it_is_admitted() {
    for policy in [
        MaintenancePolicy::Legacy,
        MaintenancePolicy::ContainFailures,
    ] {
        for draining in [false, true] {
            let store = Arc::new(Store::default());
            store.stall.store(2, Ordering::SeqCst);
            let member = Member {
                instance_id: "manager".into(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://manager.invalid".into(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 1,
            };
            let coordinator =
                OwnershipCoordinator::register_with_policy(store.clone(), member, false, policy)
                    .await
                    .unwrap();
            let id = AgentId("abandoned".into());
            abandon(&coordinator, &store, &id).await;
            store.resume.notify_one();
            let pending = || {
                let owned = coordinator.owned.lock().unwrap();
                owned
                    .get(&id)
                    .is_some_and(|slot| slot.acquisition.is_some())
            };
            {
                let _held = coordinator.acquisition.write().await;
                coordinator.poll_acquisitions().await.unwrap();
                assert!(pending());
            }
            if draining {
                coordinator.stop_admission();
                coordinator.poll_acquisitions().await.unwrap();
                assert!(pending());
                continue;
            }
            coordinator.poll_acquisitions().await.unwrap();
            assert!(!pending());
            assert!(coordinator.local(&id).await.is_none());
            let kept = coordinator.owned().await;
            let stored = store.inner.owner(&id).await.unwrap();
            if matches!(policy, MaintenancePolicy::Legacy) {
                // The grant was never published, so the poll gives it back.
                assert!(kept.is_empty() && stored.is_none());
            } else {
                assert!(kept[0].is_unpublished());
                assert_eq!(kept[0].token, stored.unwrap().token);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_abort_ends_every_write_and_keeps_its_unknown_result() {
    let store = Arc::new(Store::default());
    let coordinator = manager(store.clone(), false, 2).await;
    let renewing = AgentId("renewing".into());
    let old = coordinator.acquire(&renewing).await.unwrap().unwrap();
    store.stall.store(1, Ordering::SeqCst);
    let caller = tokio::spawn({
        let old = old.clone();
        async move { old.renew_store_owned().await }
    });
    store.entered.notified().await;
    caller.abort();
    assert!(caller.await.err().unwrap().is_cancelled());
    let acquiring = AgentId("acquiring".into());
    abandon(&coordinator, &store, &acquiring).await;
    let renewal = old.renewal.lock().unwrap().clone().unwrap();
    let acquisition = coordinator.owned.lock().unwrap()[&acquiring]
        .acquisition
        .clone()
        .unwrap();
    assert!(renewal.completed().is_none() && acquisition.completed().is_none());

    coordinator.stop_admission();
    let until = Instant::now() + Duration::from_secs(2);
    coordinator.abort_operations_until(until).await.unwrap();
    assert!(renewal.completed().is_some() && acquisition.completed().is_some());
    store.resume.notify_waiters();
    assert!(store.inner.owner(&acquiring).await.unwrap().is_none());
    // Neither result is known, so the drain does not count as settled.
    assert!(coordinator.quiesce_drain(until).await.is_err());
    let owned = coordinator.owned.lock().unwrap();
    assert!(owned[&acquiring].acquisition.is_some());
    assert!(Arc::ptr_eq(
        owned[&renewing].authority.as_ref().unwrap(),
        &old
    ));
}
