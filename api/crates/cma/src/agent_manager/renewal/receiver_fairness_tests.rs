use super::*;
use layer3_adapter::owner_protocol::TransportAuthority;

#[tokio::test(start_paused = true)]
async fn overwritten_renewal_updates_do_not_starve_cancelled_receiver_cleanup() {
    let store = DelayedStore::new(Duration::from_millis(25));
    let coordinator = coordinator(store.clone()).await;
    let healthy = coordinator
        .acquire(&AgentId("healthy".into()))
        .await
        .unwrap()
        .unwrap();
    let mut cancelled = Vec::new();
    for index in 0..8 {
        let authority = coordinator
            .acquire(&AgentId(format!("cancelled-{index}")))
            .await
            .unwrap()
            .unwrap();
        TransportAuthority::revoke(authority.as_ref());
        cancelled.push(authority);
    }
    let attempted = Arc::new(Mutex::new(BTreeMap::<AgentId, usize>::new()));
    let consumed = Arc::new(AtomicUsize::new(0));
    let running = tokio::spawn(run(coordinator.clone(), {
        let coordinator = coordinator.clone();
        let attempted = attempted.clone();
        let consumed = consumed.clone();
        move |_| {
            let coordinator = coordinator.clone();
            let attempted = attempted.clone();
            let consumed = consumed.clone();
            async move {
                consumed.fetch_add(1, Ordering::Relaxed);
                // The production consumer selects this batch when it can
                // actually process it, not on each overwritten producer tick.
                let batch = coordinator.cancelled_receivers().await;
                assert_eq!(batch.len(), 4);
                for authority in batch {
                    *attempted
                        .lock()
                        .unwrap()
                        .entry(authority.token.agent_id.clone())
                        .or_default() += 1;
                    // A missing receiver ACK consumes the bounded store/receiver
                    // deadline; it cannot release this exact durable owner.
                    assert!(coordinator
                        .handoff(&authority, std::future::pending())
                        .await
                        .is_err());
                }
                // Four timeouts plus this delay span four renewal ticks. A
                // producer-only modulo8 cursor can alias the same cohort forever.
                tokio::time::sleep(Duration::from_secs(4)).await;
                Ok(())
            }
        }
    }));
    tokio::time::sleep(Duration::from_secs(35)).await;
    assert!(coordinator.is_ready());
    assert!(healthy.is_current());
    assert!(!*coordinator.failure_signal().borrow());
    assert!(consumed.load(Ordering::Relaxed) >= 3);
    assert_eq!(
        attempted.lock().unwrap().len(),
        8,
        "slow cleanup must attempt both cancelled cohorts despite overwritten watch updates"
    );
    assert!(cancelled.iter().all(|authority| !authority.is_current()));
    healthy
        .run(store.check(&healthy.token))
        .await
        .unwrap()
        .unwrap();
    coordinator.stop_admission();
    running.await.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn receiver_cancellation_does_not_stop_healthy_supervised_owners() {
    use layer2_core::SandboxId;
    use layer3_adapter::owner_protocol::ReceiverRevocation;

    struct RefusedReceiver;
    #[async_trait::async_trait]
    impl ReceiverRevocation for RefusedReceiver {
        fn identity(&self) -> String {
            "receiver-without-revocation-ack".into()
        }

        async fn revoke(&self) -> layer3_adapter::Result<()> {
            Err(layer3_adapter::AdapterError::Unavailable(
                "receiver revocation acknowledgement unavailable".into(),
            ))
        }
    }

    let store = DelayedStore::new(Duration::from_millis(25));
    let manager = coordinator(store.clone()).await;
    let cancelled_id = AgentId("cancelled-receiver".into());
    let healthy_id = AgentId("healthy-local".into());
    let local_parent = SandboxId("sandbox-local-receivers".into());
    store
        .inner
        .set_parent(cancelled_id.clone(), local_parent.clone());
    store.inner.set_parent(healthy_id.clone(), local_parent);
    let cancelled = manager.acquire(&cancelled_id).await.unwrap().unwrap();
    let healthy = manager.acquire(&healthy_id).await.unwrap().unwrap();
    let peer = OwnershipCoordinator::register(
        store.clone(),
        Member {
            instance_id: "peer".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://peer:8080".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
        },
    )
    .await
    .unwrap();
    let membership = store.membership().await.unwrap();
    let peer_parent = (0..128)
        .map(|index| SandboxId(format!("sandbox-peer-{index}")))
        .find(|parent| {
            store
                .inner
                .preferred_member(parent, &membership)
                .unwrap()
                .is_some_and(|member| member.instance_id == peer.instance_id)
        })
        .expect("fixture contains a peer-preferred Sandbox");
    let peer_id = AgentId("healthy-peer".into());
    store.inner.set_parent(peer_id.clone(), peer_parent.clone());
    let peer_owner = peer.acquire(&peer_id).await.unwrap().unwrap();
    assert_eq!(
        peer_owner.placement_target().unwrap().sandbox_id,
        peer_parent
    );
    cancelled
        .register_receiver(Arc::new(RefusedReceiver))
        .unwrap();
    let original = store
        .owner(&cancelled.token.agent_id)
        .await
        .unwrap()
        .unwrap();
    // Model the receiver's irreversible cancellation before any renewal starts.
    // Adapter tests cover the negotiation errors that call this same method.
    TransportAuthority::revoke(cancelled.as_ref());
    let running = tokio::spawn(run(manager.clone(), |_| std::future::pending()));
    let peer_running = tokio::spawn(run(peer.clone(), |_| std::future::pending()));
    // Receiver cleanup is blocked. It cannot release or revive local authority,
    // and the supervisor must keep unrelated local/peer ownership available.
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        manager.is_ready(),
        "receiver cancellation failed the whole manager"
    );
    assert!(peer.is_ready());
    assert!(!running.is_finished());
    assert!(!peer_running.is_finished());
    assert_eq!(
        store
            .owner(&cancelled.token.agent_id)
            .await
            .unwrap()
            .unwrap(),
        original,
        "no in-flight renewal and no receiver ACK: original durable lease remains"
    );
    assert!(!cancelled.is_current());
    let executed = AtomicUsize::new(0);
    assert!(cancelled
        .run(async { executed.fetch_add(1, Ordering::Relaxed) })
        .await
        .is_err());
    assert_eq!(executed.load(Ordering::Relaxed), 0);

    // Advance past a full lease lifetime, with both real supervisors running.
    tokio::time::sleep(Duration::from_secs(20)).await;
    for (coordinator, owner) in [(&manager, &healthy), (&peer, &peer_owner)] {
        assert!(coordinator.is_ready());
        assert!(owner.is_current());
        assert!(!*coordinator.failure_signal().borrow());
        owner.run(store.check(&owner.token)).await.unwrap().unwrap();
        assert_eq!(
            store
                .owner(&owner.token.agent_id)
                .await
                .unwrap()
                .unwrap()
                .token,
            owner.token
        );
    }
    assert!(!cancelled.is_current());
    manager.stop_admission();
    peer.stop_admission();
    running.await.unwrap().unwrap();
    peer_running.await.unwrap().unwrap();
}
