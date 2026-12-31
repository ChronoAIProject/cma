use super::*;
use crate::agent_ownership::{
    test_support::MemoryOwnershipStore, Member, OwnershipStore, DEFAULT_MAX_OWNED_AGENTS,
    PROTOCOL_VERSION,
};
use cma_types::AgentId;
use std::{
    sync::{atomic::{AtomicUsize, Ordering}, Mutex},
    time::Duration,
};

async fn fixture() -> (
    Arc<MemoryOwnershipStore>,
    Arc<OwnershipCoordinator>,
    Arc<Authority>,
) {
    let store = Arc::new(MemoryOwnershipStore::at_fixed_time(1));
    let coordinator = OwnershipCoordinator::register(
        store.clone(),
        Member {
            instance_id: "manager".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://manager:8080".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
        },
    )
    .await
    .unwrap();
    let authority = coordinator
        .acquire(&AgentId("agent".into()))
        .await
        .unwrap()
        .unwrap();
    coordinator.stop_admission();
    (store, coordinator, authority)
}

#[tokio::test(start_paused = true)]
async fn refused_receiver_is_identified_without_releasing_its_lease() {
    let (store, coordinator, authority) = fixture().await;
    let original = store.owner(&authority.token.agent_id).await.unwrap();
    let attempts = AtomicUsize::new(0);
    let retry_error = OwnershipError::Unavailable("receiver acknowledgement missing".into());
    let failure = handoff(&coordinator, &authority, deadline(), || async {
        if attempts.fetch_add(1, Ordering::Relaxed) == 0 {
            Err(OwnershipError::Unavailable("initial receiver error".into()))
        } else {
            Err(retry_error.clone())
        }
    })
    .await
    .unwrap_err();
    assert_eq!(attempts.load(Ordering::Relaxed), 2);
    assert_eq!(failure.phase, "receiver_revocation");
    assert_eq!(failure.error, retry_error);
    assert!(!authority.is_current());
    assert_eq!(
        store.owner(&authority.token.agent_id).await.unwrap(),
        original
    );
}

#[tokio::test(start_paused = true)]
async fn drain_returns_a_non_retryable_receiver_error_without_releasing_custody() {
    let (store, coordinator, authority) = fixture().await;
    let original = store.owner(&authority.token.agent_id).await.unwrap();
    let attempts = AtomicUsize::new(0);
    let error = OwnershipError::Invalid("receiver binding changed".into());
    let failure = handoff(&coordinator, &authority, deadline(), || async {
        attempts.fetch_add(1, Ordering::Relaxed);
        Err(error.clone())
    })
    .await
    .unwrap_err();
    assert_eq!(attempts.load(Ordering::Relaxed), 1);
    assert_eq!(failure.phase, "receiver_revocation");
    assert_eq!(failure.error, error);
    assert!(!authority.is_current());
    assert_eq!(
        store.owner(&authority.token.agent_id).await.unwrap(),
        original
    );
}

#[tokio::test(start_paused = true)]
async fn receiver_timeout_is_identified_without_releasing_its_lease() {
    let (store, coordinator, authority) = fixture().await;
    let original = store.owner(&authority.token.agent_id).await.unwrap();
    let failure = handoff(&coordinator, &authority, deadline(), std::future::pending)
        .await
        .unwrap_err();
    assert_eq!(failure.phase, "receiver_revocation");
    assert!(matches!(failure.error, OwnershipError::Unavailable(_)));
    assert!(!authority.is_current());
    assert_eq!(
        store.owner(&authority.token.agent_id).await.unwrap(),
        original
    );
}

#[tokio::test(start_paused = true)]
async fn release_failure_is_distinct_and_retry_does_not_revive_authority() {
    let (store, coordinator, authority) = fixture().await;
    let original = store.owner(&authority.token.agent_id).await.unwrap();
    let failure = handoff(&coordinator, &authority, deadline(), || async {
        store.partition(true);
        Ok(())
    })
    .await
    .unwrap_err();
    assert_eq!(failure.phase, "durable_release");
    assert_eq!(
        failure.error,
        OwnershipError::Unavailable("synthetic store partition".into())
    );
    store.partition(false);
    assert_eq!(
        store.owner(&authority.token.agent_id).await.unwrap(),
        original
    );
    assert!(!authority.is_current());
    handoff(&coordinator, &authority, deadline(), || async { Ok(()) })
        .await
        .unwrap();
    assert!(store
        .owner(&authority.token.agent_id)
        .await
        .unwrap()
        .is_none());
    assert!(!authority.is_current());
}

#[tokio::test(start_paused = true)]
async fn drain_retries_an_unconfirmed_receiver_and_waits_for_its_acknowledgement() {
    let (store, coordinator, authority) = fixture().await;
    let original = store.owner(&authority.token.agent_id).await.unwrap();
    let calls = Mutex::new(Vec::new());
    handoff(&coordinator, &authority, deadline(), || async {
        assert_eq!(
            store.owner(&authority.token.agent_id).await.unwrap(),
            original
        );
        assert!(!authority.is_current());
        let first = {
            let mut calls = calls.lock().unwrap();
            let first = calls.is_empty();
            calls.push(if first { "first revoke" } else { "retry" });
            first
        };
        if first {
            return Err(OwnershipError::Unavailable(
                "receiver request failed".into(),
            ));
        }
        // The adapter permits a receiver reply after the two-second store deadline.
        tokio::time::sleep(Duration::from_millis(2_500)).await;
        assert_eq!(
            store.owner(&authority.token.agent_id).await.unwrap(),
            original
        );
        calls.lock().unwrap().push("receiver acknowledged");
        Ok(())
    })
    .await
    .unwrap();
    assert!(store
        .owner(&authority.token.agent_id)
        .await
        .unwrap()
        .is_none());
    let mut calls = calls.into_inner().unwrap();
    calls.push("owner released");
    assert_eq!(
        calls,
        [
            "first revoke",
            "retry",
            "receiver acknowledged",
            "owner released"
        ]
    );
    assert!(coordinator
        .acquire(&authority.token.agent_id)
        .await
        .is_err());
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(23)
}

#[tokio::test(start_paused = true)]
async fn legacy_drain_revokes_then_joins_lifecycle_then_detaches_and_releases() {
    let (store, coordinator, authority) = fixture().await;
    let original = store.owner(&authority.token.agent_id).await.unwrap();
    let completed = tokio::sync::Mutex::new(false);
    let calls = Mutex::new(Vec::new());
    let until = deadline();

    drain_legacy(
        &completed,
        &coordinator,
        until,
        |lifecycle_until| {
            let (store, authority, original, calls) = (&store, &authority, &original, &calls);
            async move {
                assert_eq!(lifecycle_until, until);
                assert!(!authority.is_current());
                assert_eq!(&store.owner(&authority.token.agent_id).await.unwrap(), original);
                calls.lock().unwrap().push("lifecycle drained");
                Ok(())
            }
        },
        |token| {
            assert_eq!(token, &authority.token);
            calls.lock().unwrap().push("detached");
        },
    )
    .await
    .unwrap();
    assert!(store.owner(&authority.token.agent_id).await.unwrap().is_none());
    calls.lock().unwrap().push("released");
    assert_eq!(*calls.lock().unwrap(), ["lifecycle drained", "detached", "released"]);
    assert!(*completed.lock().await);

    drain_legacy(
        &completed,
        &coordinator,
        until,
        |_| async { panic!("a completed drain must not rejoin lifecycle") },
        |_| panic!("a completed drain must not detach again"),
    )
    .await
    .unwrap();
}
