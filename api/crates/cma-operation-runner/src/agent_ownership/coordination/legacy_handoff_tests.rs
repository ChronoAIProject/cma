use super::test_support::MemoryOwnershipStore;
use super::*;
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

async fn start(store: Arc<MemoryOwnershipStore>) -> Arc<OwnershipCoordinator> {
    OwnershipCoordinator::register(
        store,
        Member {
            instance_id: "manager".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://manager:8080".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 256,
        },
    )
    .await
    .unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_drain_handoff_starts_only_after_the_drain() {
    let store = Arc::new(MemoryOwnershipStore::default());
    let coordinator = start(store.clone()).await;
    let id = AgentId("agent".into());
    let authority = coordinator.acquire(&id).await.unwrap().unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    let early = coordinator
        .handoff_during_drain(&authority, async { panic!("not admitted") }, until)
        .await;
    assert_eq!(early, Err(OwnershipError::Stale));
    assert!(authority.is_current());
    assert!(store.owner(&id).await.unwrap().is_some());

    coordinator.begin_drain().await;
    coordinator
        .handoff_during_drain(&authority, async { Ok(()) }, until)
        .await
        .unwrap();
    assert!(!authority.is_current());
    assert!(store.owner(&id).await.unwrap().is_none());
    assert!(coordinator.owned().await.is_empty());
    // A settled owner answers again without another revocation.
    coordinator
        .handoff_during_drain(&authority, async { panic!("already settled") }, until)
        .await
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_revoked_owner_refuses_a_legacy_acquisition_until_it_is_handed_off() {
    let store = Arc::new(MemoryOwnershipStore::default());
    let coordinator = start(store.clone()).await;
    let id = AgentId("agent".into());
    let old = coordinator.acquire(&id).await.unwrap().unwrap();
    let again = coordinator.acquire(&id).await.unwrap().unwrap();
    assert!(Arc::ptr_eq(&old, &again));
    old.revoke();
    assert!(matches!(
        coordinator.acquire(&id).await,
        Err(OwnershipError::Stale)
    ));
    coordinator.handoff(&old, async { Ok(()) }).await.unwrap();
    let new = coordinator.acquire(&id).await.unwrap().unwrap();
    assert!(new.token.epoch > old.token.epoch);
    // The settled owner cannot touch the slot of its successor.
    coordinator.handoff(&old, async { Ok(()) }).await.unwrap();
    assert!(new.is_current());
    assert_eq!(coordinator.owned().await.len(), 1);
}
