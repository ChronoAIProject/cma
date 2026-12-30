use super::test_support::MemoryOwnershipStore;
use super::*;
use std::{sync::Arc, time::Duration};

async fn start(store: Arc<MemoryOwnershipStore>, id: &str) -> Arc<OwnershipCoordinator> {
    OwnershipCoordinator::register(
        store,
        Member {
            instance_id: id.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: format!("http://{id}:8080"),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 256,
        },
    )
    .await
    .unwrap()
}

async fn claim(instances: &[Arc<OwnershipCoordinator>], id: &AgentId) -> Arc<Authority> {
    let mut authority = None;
    for instance in instances {
        if let Some(acquired) = instance.acquire(id).await.unwrap() {
            assert!(authority.is_none());
            authority = Some(acquired);
        }
    }
    authority.expect("one live member can claim")
}

#[tokio::test(start_paused = true)]
async fn two_and_three_instances_keep_live_owner_when_other_local_registries_are_empty() {
    for count in [2, 3] {
        let store = MemoryOwnershipStore::default();
        let mut instances = Vec::new();
        for index in 0..count {
            instances.push(start(store.client(), &format!("instance-{index}")).await);
        }
        let id = AgentId("agent".into());
        let authority = claim(&instances, &id).await;
        for instance in &instances {
            if instance.instance_id != authority.token.instance_id {
                assert!(instance.local(&id).await.is_none());
                assert!(instance.acquire(&id).await.unwrap().is_none());
            }
        }
        assert_eq!(
            store.owner(&id).await.unwrap().unwrap().token,
            authority.token
        );
    }
}

#[tokio::test(start_paused = true)]
async fn just_renewed_loss_waits_for_expiry_then_allows_one_successor() {
    let store = MemoryOwnershipStore::default();
    let instances = vec![
        start(store.client(), "a").await,
        start(store.client(), "b").await,
        start(store.client(), "c").await,
    ];
    let id = AgentId("agent".into());
    let old = claim(&instances, &id).await;
    let crashed = instances
        .iter()
        .find(|instance| instance.instance_id == old.token.instance_id)
        .unwrap();
    crashed.maintain().await.unwrap();
    let survivors: Vec<_> = instances
        .iter()
        .filter(|instance| instance.instance_id != old.token.instance_id)
        .cloned()
        .collect();
    let started = tokio::time::Instant::now();
    let ticks = DEFAULT_LEASE_MS.div_ceil(HEARTBEAT_INTERVAL_MS);
    for tick in 1..=ticks {
        tokio::time::advance(Duration::from_millis(HEARTBEAT_INTERVAL_MS)).await;
        for survivor in &survivors {
            survivor.maintain().await.unwrap();
        }
        if tick < ticks {
            for survivor in &survivors {
                assert!(survivor.acquire(&id).await.unwrap().is_none());
            }
        }
    }
    let successor = claim(&survivors, &id).await;
    assert!(successor.token.epoch > old.token.epoch);
    assert!(!old.is_current());
    assert_eq!(store.check(&old.token).await, Err(OwnershipError::Stale));
    // This proves the ownership portion only. Runtime attach and user-service
    // readiness still require the measured end-to-end recovery gate.
    assert!(started.elapsed() <= Duration::from_secs(15));
}

#[tokio::test(start_paused = true)]
async fn partition_skips_ticks_and_old_epoch_expires_before_takeover_and_late_completion() {
    let store = MemoryOwnershipStore::default();
    let clients: Vec<_> = (0..3).map(|_| store.client()).collect();
    let mut instances = Vec::new();
    for (index, client) in clients.iter().enumerate() {
        instances.push(start(client.clone(), &format!("instance-{index}")).await);
    }
    let id = AgentId("agent".into());
    let old = claim(&instances, &id).await;
    let owner = instances
        .iter()
        .position(|instance| instance.instance_id == old.token.instance_id)
        .unwrap();
    let waiting = tokio::spawn({
        let old = old.clone();
        async move { old.run(std::future::pending::<()>()).await }
    });
    clients[owner].partition(true);
    let healthy: Vec<_> = instances
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != owner)
        .map(|(_, instance)| instance.clone())
        .collect();
    // The isolated owner skips unavailable heartbeats. It renews nothing, so
    // its existing deadlines end before any peer can take over the Agent.
    let partitioned = tokio::time::Instant::now();
    let mut failed_at = None;
    let mut new = None;
    for step in 1..=60 {
        tokio::time::advance(Duration::from_millis(500)).await;
        if step % 6 == 0 {
            for peer in &healthy {
                peer.maintain().await.unwrap();
            }
            match instances[owner].maintain().await {
                Ok(handoffs) => assert!(handoffs.is_empty() && failed_at.is_none()),
                Err(_) => {
                    failed_at.get_or_insert(partitioned.elapsed());
                }
            }
        }
        if new.is_none() {
            for peer in &healthy {
                if let Some(successor) = peer.acquire(&id).await.unwrap() {
                    assert!(!old.is_current(), "successor overlapped a live owner");
                    assert!(successor.token.epoch > old.token.epoch);
                    assert!(new.replace(successor).is_none());
                }
            }
        }
        if new.is_none() {
            assert_eq!(store.owner(&id).await.unwrap().unwrap().token, old.token);
        }
        assert_eq!(
            instances[owner].is_ready(),
            partitioned.elapsed() < Duration::from_millis(DEFAULT_LEASE_MS)
        );
    }
    assert_eq!(failed_at, Some(Duration::from_millis(DEFAULT_LEASE_MS)));
    assert_eq!(waiting.await.unwrap(), Err(OwnershipError::Stale));
    let new = new.expect("a healthy peer claims the Agent after expiry");
    clients[owner].partition(false);
    assert_eq!(store.check(&old.token).await, Err(OwnershipError::Stale));
    assert!(instances[owner].acquire(&id).await.is_err());
    assert!(old.run(async { "late provider result" }).await.is_err());
    assert!(new.is_current());
    store.check(&new.token).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn scale_up_rebalances_existing_agents_and_drain_releases_without_expiry() {
    let store = MemoryOwnershipStore::default();
    let mut instances = vec![
        start(store.client(), "a").await,
        start(store.client(), "b").await,
    ];
    let ids: Vec<_> = (0..18)
        .map(|index| AgentId(format!("agent-{index}")))
        .collect();
    for id in &ids {
        claim(&instances, id).await;
    }
    instances.push(start(store.client(), "c").await);
    let mut handed_off = 0;
    for _ in 0..6 {
        for instance in &instances {
            for authority in instance.maintain().await.unwrap() {
                instance
                    .handoff(&authority, async { Ok(()) })
                    .await
                    .unwrap();
                handed_off += 1;
            }
        }
        for id in &ids {
            for instance in &instances {
                instance.acquire(id).await.unwrap();
            }
        }
    }
    assert!(handed_off > 0);
    let draining = instances.pop().unwrap();
    let revoked = draining.begin_drain().await;
    assert!(!revoked.is_empty());
    assert!(!draining.is_ready());
    for authority in revoked {
        assert!(!authority.is_current());
        draining
            .handoff(&authority, async { Ok(()) })
            .await
            .unwrap();
        let replacement = claim(&instances, &authority.token.agent_id).await;
        assert!(replacement.token.epoch > authority.token.epoch);
    }
}

#[tokio::test(start_paused = true)]
async fn failed_receiving_runtime_revocation_does_not_release_durable_owner() {
    let store = MemoryOwnershipStore::default();
    let instance = start(store.client(), "a").await;
    let id = AgentId("agent".into());
    let authority = instance.acquire(&id).await.unwrap().unwrap();
    assert!(instance
        .handoff(&authority, async {
            Err(OwnershipError::Unavailable(
                "synthetic runtime partition".into(),
            ))
        })
        .await
        .is_err());
    assert!(!authority.is_current());
    assert_eq!(
        store.owner(&id).await.unwrap().unwrap().token,
        authority.token
    );
}

#[tokio::test(start_paused = true)]
async fn reconciliation_owner_page_rechecks_expiry_and_local_slots() {
    let store = Arc::new(MemoryOwnershipStore::default());
    let foreign = start(store.clone(), "foreign").await;
    let first = AgentId("first".into());
    let handoff = AgentId("handoff".into());
    let expiring = AgentId("expiring".into());
    foreign.acquire(&first).await.unwrap().unwrap();
    let old = foreign.acquire(&handoff).await.unwrap().unwrap();
    foreign.acquire(&expiring).await.unwrap().unwrap();
    let settling = std::time::Duration::from_millis(50);
    let lease = std::time::Duration::from_millis(DEFAULT_LEASE_MS);
    tokio::time::advance(lease - settling).await;
    let coordinator = start(store.clone(), "manager").await;
    assert_eq!(store.reconciliation_reads(), 0);
    let mut owners = coordinator
        .observe_foreign_reconciliation_owners([&first, &handoff, &expiring])
        .await;
    assert_eq!(store.reconciliation_reads(), 1);
    let first_deadline = coordinator
        .foreign_reconciliation_defer_until(&mut owners, &first)
        .expect("live foreign lease returns its wake deadline");
    assert!(first_deadline > tokio::time::Instant::now());
    assert!(!coordinator.defer_reconciliation_for_foreign_owner(&mut owners, &first));

    foreign.begin_drain().await;
    foreign.handoff(&old, async { Ok(()) }).await.unwrap();
    let local = coordinator.acquire(&handoff).await.unwrap().unwrap();
    assert!(local.token.epoch > old.token.epoch);
    assert!(!coordinator.defer_reconciliation_for_foreign_owner(&mut owners, &handoff));

    tokio::time::advance(settling).await;
    assert!(!coordinator.defer_reconciliation_for_foreign_owner(&mut owners, &expiring));
    let replacement = coordinator.acquire(&expiring).await.unwrap().unwrap();
    assert_eq!(replacement.token.epoch, 2);
}

#[tokio::test(start_paused = true)]
async fn reconciliation_owner_observation_is_single_use_at_the_exact_cutoff() {
    let coordinator = start(Arc::new(MemoryOwnershipStore::default()), "manager").await;
    let before = AgentId("before-cutoff".into());
    let at = AgentId("at-cutoff".into());
    let queried_at = tokio::time::Instant::now();
    let rows = [&before, &at].map(|id| ReconciliationOwner {
        token: OwnershipToken {
            agent_id: id.clone(),
            instance_id: "peer".into(),
            epoch: 1,
            protocol: PROTOCOL_VERSION,
        },
        remaining_ms: 10,
    });
    let mut observed = coordinator
        .observe_page_owners([&before, &at], Some((queried_at, rows.into())))
        .await;
    let span = Duration::from_millis(10);
    let tick = Duration::from_nanos(1);
    let cutoff = queried_at + span;
    tokio::time::advance(span - tick).await;
    assert_eq!(
        coordinator.foreign_reconciliation_defer_until(&mut observed, &before),
        Some(cutoff)
    );
    assert_eq!(
        coordinator.foreign_reconciliation_defer_until(&mut observed, &before),
        None
    );
    tokio::time::advance(tick).await;
    assert_eq!(tokio::time::Instant::now(), cutoff);
    assert_eq!(
        coordinator.foreign_reconciliation_defer_until(&mut observed, &at),
        None
    );
}

#[tokio::test(start_paused = true)]
async fn reconciliation_owner_page_consumes_the_first_row_even_if_refused() {
    let coordinator = start(Arc::new(MemoryOwnershipStore::default()), "manager").await;
    let live = AgentId("live".into());
    let local = AgentId("local".into());
    let empty = AgentId("empty".into());
    let zero_epoch = AgentId("zero-epoch".into());
    let wrong_protocol = AgentId("wrong-protocol".into());
    let absent = AgentId("absent".into());
    let outside = AgentId("outside".into());
    let row = |id: &AgentId, member: &str, epoch, protocol, remaining_ms| ReconciliationOwner {
        token: OwnershipToken {
            agent_id: id.clone(),
            instance_id: member.into(),
            epoch,
            protocol,
        },
        remaining_ms,
    };
    let queried_at = tokio::time::Instant::now();
    let mut observed = coordinator
        .observe_page_owners(
            [&live, &local, &empty, &zero_epoch, &wrong_protocol, &absent],
            Some((
                queried_at,
                vec![
                    row(&live, "peer", 1, PROTOCOL_VERSION, 10),
                    row(&live, "peer", 2, PROTOCOL_VERSION, 1900),
                    row(&local, "manager", 1, PROTOCOL_VERSION, 300),
                    row(&local, "peer", 2, PROTOCOL_VERSION, 300),
                    row(&empty, "", 1, PROTOCOL_VERSION, 300),
                    row(&zero_epoch, "peer", 0, PROTOCOL_VERSION, 300),
                    row(&wrong_protocol, "peer", 1, PROTOCOL_VERSION + 1, 300),
                    row(&outside, "peer", 1, PROTOCOL_VERSION, 300),
                ],
            )),
        )
        .await;
    assert!(observed.unowned().iter().eq([&absent]));
    assert_eq!(
        coordinator.foreign_reconciliation_defer_until(&mut observed, &live),
        Some(queried_at + Duration::from_millis(10))
    );
    for id in [
        &live,
        &local,
        &empty,
        &zero_epoch,
        &wrong_protocol,
        &absent,
        &outside,
    ] {
        assert_eq!(
            coordinator.foreign_reconciliation_defer_until(&mut observed, id),
            None
        );
    }
}
