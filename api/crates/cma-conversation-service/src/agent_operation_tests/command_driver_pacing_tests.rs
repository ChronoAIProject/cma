use crate::agent_command_worker::AgentCommandWorker;
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use layer2_core::agent_ownership::{
    test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, PROTOCOL_VERSION,
};

async fn manager(leases: Arc<MemoryOwnershipStore>, name: &str) -> Arc<OwnershipCoordinator> {
    OwnershipCoordinator::register(
        leases,
        Member {
            instance_id: name.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: format!("http://{name}:8080"),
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
async fn ordinary_discovery_skips_foreign_work_only_while_ownership_is_confirmed() {
    use super::super::super::ledger_tests::{record, reservation};
    use std::time::SystemTime;

    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    let (sender, _) = recording_sender(Ok(()));
    let operations = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    let execution = Execution::new(store.clone(), operations, Behavior::Execute);
    let leases = Arc::new(MemoryOwnershipStore::default());
    let owner = manager(leases.client(), "owner").await;
    let held = owner.acquire(&agent.id).await.unwrap().unwrap();
    let peer = manager(leases.clone(), "peer").await;
    let local = execution
        .worker("owner")
        .with_ownership(Some(owner.clone()));
    let remote = execution.worker("peer").with_ownership(Some(peer.clone()));
    let page = PageRequest::new(50, None).unwrap();
    let now = SystemTime::now();
    let mut expired = reservation(&agent, &parent, "expired");
    expired.admitted_at = layer2_core::rfc3339_at(now - Duration::from_secs(301));
    expired.queue_deadline = layer2_core::rfc3339_at(now - Duration::from_secs(1));
    let expired = record(store.reserve_command(expired).await.unwrap());
    let due = remote.discover_scheduled(&page).await.unwrap().page;
    assert_eq!(due.items.len(), 1);
    assert_eq!(due.items[0].id, expired.receipt.envelope.command_id);
    remote.run_scheduled(&due.items[0].id).await.unwrap();

    for key in ["first", "second"] {
        reserve_command_fixture(&store, &agent, &parent, key, AgentCommand::message(key)).await;
    }
    assert_eq!(
        local
            .discover_scheduled(&page)
            .await
            .unwrap()
            .page
            .items
            .len(),
        2
    );
    assert!(remote
        .discover_scheduled(&page)
        .await
        .unwrap()
        .page
        .items
        .is_empty());
    let first = remote
        .discover_scheduled(&PageRequest::new(1, None).unwrap())
        .await
        .unwrap();
    assert!(first.page.items.is_empty());
    assert!(first.page.next.is_some());

    leases.partition(true);
    assert_eq!(
        remote
            .discover_scheduled(&page)
            .await
            .unwrap()
            .page
            .items
            .len(),
        2
    );
    leases.partition(false);
    owner.begin_drain().await;
    owner.handoff(&held, async { Ok(()) }).await.unwrap();
    let successor = peer.acquire(&agent.id).await.unwrap().unwrap();
    assert!(successor.token.epoch > held.token.epoch);
    assert_eq!(
        remote
            .discover_scheduled(&page)
            .await
            .unwrap()
            .page
            .items
            .len(),
        2
    );
}

#[tokio::test(start_paused = true)]
async fn worker_dispatched_cooldown_and_head_fallback_preserve_full_reconciliation() {
    for delay in [Duration::ZERO, Duration::from_secs(1)] {
        let (store, agent, parent) = fixture(AgentStatus::Ready).await;
        let admitted = reserve_command_fixture(
            &store,
            &agent,
            &parent,
            "paced",
            AgentCommand::message("one"),
        )
        .await;
        let (sender, _) = recording_sender(Ok(()));
        let operations = AgentOperationService::new(
            store.clone(),
            TestRuntimeRegistry::new(full_capabilities(), sender),
        );
        let execution = Execution::new(store.clone(), operations, Behavior::Execute);
        let id = &admitted.receipt.envelope.command_id;
        execution
            .worker("dispatch")
            .run_scheduled(id)
            .await
            .unwrap();
        let uncertain = Arc::new(UncertainStore {
            inner: store.clone(),
            fail_reads: AtomicBool::new(false),
            head_reads: AtomicUsize::new(0),
            head_timeout: AtomicBool::new(false),
            lose_renewal_reply: false,
            releases: AtomicUsize::new(0),
        });
        let worker = AgentCommandWorker::with_recheck_delay(
            uncertain.clone(),
            execution,
            "paced".into(),
            delay,
        )
        .unwrap();
        assert_eq!(worker.run_scheduled(id).await.unwrap(), delay);
        let page = PageRequest::new(50, None).unwrap();
        let discovery = worker.discover_scheduled(&page).await.unwrap();
        assert!(!discovery.heads_failed);
        assert_eq!(discovery.page.items.len(), 1);
        assert_eq!(discovery.page.items[0].reconcile_current, !delay.is_zero());
        assert!(discovery.page.items[0].dispatched);
        assert_eq!(
            uncertain.head_reads.load(Ordering::SeqCst),
            usize::from(!delay.is_zero())
        );
        let current = store.get_agent(&agent.id).await.unwrap().unwrap();
        let queued = reserve_command_fixture(
            &store,
            &current,
            &parent,
            "next",
            AgentCommand::message("next"),
        )
        .await;
        let queued_id = queued.receipt.envelope.command_id;
        let waiting = worker.discover_scheduled(&page).await.unwrap();
        assert_eq!(
            waiting.page.items.iter().any(|item| item.id == queued_id),
            delay.is_zero()
        );
        assert!(waiting.page.items.iter().any(|item| &item.id == id));
        for timeout in [false, true] {
            uncertain.fail_reads.store(!timeout, Ordering::SeqCst);
            uncertain.head_timeout.store(timeout, Ordering::SeqCst);
            let discovery = worker.discover_scheduled(&page).await.unwrap();
            assert_eq!(discovery.heads_failed, !delay.is_zero());
            assert!(discovery
                .page
                .items
                .iter()
                .all(|item| !item.reconcile_current));
            assert!(discovery.page.items.iter().any(|item| item.id == queued_id));
            if delay.is_zero() {
                assert_eq!(uncertain.head_reads.load(Ordering::SeqCst), 0);
            }
        }
        uncertain.fail_reads.store(false, Ordering::SeqCst);
        uncertain.head_timeout.store(false, Ordering::SeqCst);
        DurableAgentUpdateRecorder::new(store.clone())
            .record_update(
                &agent.id,
                3,
                &mut AgentMessageAssembly::default(),
                &ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
        assert_eq!(worker.run_scheduled(id).await.unwrap(), Duration::ZERO);
        assert_eq!(
            store.get_command(id).await.unwrap().unwrap().status,
            AgentResponseStatus::Completed
        );
        assert_eq!(worker.run_scheduled(id).await.unwrap(), Duration::ZERO);
        let ready = worker.discover_scheduled(&page).await.unwrap();
        assert_eq!(ready.page.items.len(), 1);
        assert_eq!(ready.page.items[0].id, queued_id);
    }
}

#[tokio::test(start_paused = true)]
async fn only_the_confirmed_owner_discovers_an_expired_targeted_stop() {
    use super::super::super::ledger_tests::{record, reservation};
    let (store, mut agent, parent) = fixture(AgentStatus::Working).await;
    let revision = agent.revision;
    agent.conversation.active_turn = Some(1);
    agent.revision += 1;
    store.save_agent(revision, agent.clone()).await.unwrap();
    let mut request = reservation(&agent, &parent, "expired-stop");
    request.response_id = None;
    request.envelope.command = AgentCommand::Interrupt;
    request.envelope.request_fingerprint = request.envelope.command.fingerprint().unwrap();
    let now = std::time::SystemTime::now();
    request.admitted_at = layer2_core::rfc3339_at(now - Duration::from_secs(6));
    request.queue_deadline = layer2_core::rfc3339_at(now - Duration::from_secs(1));
    let stop = record(store.reserve_command(request).await.unwrap());
    assert_eq!(stop.target_turn, Some(1));
    let (sender, _) = recording_sender(Ok(()));
    let operations = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    let execution = Execution::new(store.clone(), operations, Behavior::Execute);
    let page = PageRequest::new(50, None).unwrap();
    let leases = Arc::new(MemoryOwnershipStore::default());
    let owner = manager(leases.client(), "owner").await;
    let held = owner.acquire(&agent.id).await.unwrap().unwrap();
    let local = execution
        .worker("owner")
        .with_ownership(Some(owner.clone()));
    let mut discovered = local
        .discover_scheduled(&page)
        .await
        .unwrap()
        .page
        .items
        .len();
    let mut peers = Vec::new();
    for member in ["first", "second", "third", "fourth"] {
        let peer = manager(leases.clone(), member).await;
        let remote = execution.worker(member).with_ownership(Some(peer.clone()));
        discovered += remote
            .discover_scheduled(&page)
            .await
            .unwrap()
            .page
            .items
            .len();
        peers.push((peer, remote));
    }
    assert_eq!(discovered, 1);
    leases.partition(true);
    assert_eq!(
        peers[0]
            .1
            .discover_scheduled(&page)
            .await
            .unwrap()
            .page
            .items
            .len(),
        1
    );
    leases.partition(false);
    owner.begin_drain().await;
    owner.handoff(&held, async { Ok(()) }).await.unwrap();
    let mut successor = None;
    for (peer, worker) in peers {
        if let Some(acquired) = peer.acquire(&agent.id).await.unwrap() {
            assert!(acquired.token.epoch > held.token.epoch);
            assert!(successor.replace(worker).is_none());
        }
    }
    let remote = successor.expect("one successor must take over");
    let next = remote.discover_scheduled(&page).await.unwrap().page;
    assert_eq!(next.items.len(), 1);
    remote.run_scheduled(&next.items[0].id).await.unwrap();
    let command = store.get_command(&next.items[0].id).await.unwrap().unwrap();
    assert_eq!(
        command.work.failure.unwrap().code,
        CommandFailureCode::QueueTimeout
    );
    assert!(command.work.dispatch.is_none());
}

#[tokio::test(start_paused = true)]
async fn interrupt_lookahead_returns_the_pending_target_before_unrelated_head_io() {
    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    let source = reserve_command_fixture(
        &store,
        &agent,
        &parent,
        "source",
        AgentCommand::message("one"),
    )
    .await;
    let (sender, _) = recording_sender(Ok(()));
    let operations = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    let execution = Execution::new(store.clone(), operations, Behavior::Execute);
    execution
        .worker("dispatch")
        .run_scheduled(&source.receipt.envelope.command_id)
        .await
        .unwrap();
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    let stop = reserve_command_fixture(&store, &current, &parent, "stop", AgentCommand::Interrupt).await;
    let observed = Arc::new(UncertainStore {
        inner: store,
        fail_reads: AtomicBool::new(false),
        head_reads: AtomicUsize::new(0),
        head_timeout: AtomicBool::new(true),
        lose_renewal_reply: false,
        releases: AtomicUsize::new(0),
    });
    let worker = AgentCommandWorker::with_recheck_delay(
        observed.clone(),
        execution,
        "scanner".into(),
        Duration::from_secs(1),
    )
    .unwrap();
    let page = PageRequest::new(50, None).unwrap();
    let start = tokio::time::Instant::now();
    let priority = worker.discover_scheduled_page(&page, true).await.unwrap();
    assert_eq!(
        start.elapsed(),
        Duration::ZERO,
        "interrupt lookahead waited on optional reconciliation"
    );
    assert_eq!(observed.head_reads.load(Ordering::SeqCst), 0);
    assert_eq!(priority.page.items.len(), 1);
    let interrupt = &priority.page.items[0];
    assert!(interrupt.interrupt);
    assert_eq!(interrupt.id, stop.receipt.envelope.command_id);
    assert_eq!(interrupt.turn_wait_agent.as_ref(), Some(&agent.id));
    let ordinary = worker.discover_scheduled(&page).await.unwrap();
    assert!(ordinary.heads_failed);
    assert_eq!(observed.head_reads.load(Ordering::SeqCst), 1);
    assert_eq!(ordinary.page.items.len(), 2);
    assert!(ordinary
        .page
        .items
        .iter()
        .any(|item| item.dispatched && item.id == source.receipt.envelope.command_id));

    let leases = Arc::new(MemoryOwnershipStore::default());
    let owner = manager(leases.client(), "owner").await;
    let held = owner.acquire(&agent.id).await.unwrap().unwrap();
    let peer = manager(leases.clone(), "peer").await;
    let remote = worker.with_ownership(Some(peer.clone()));
    let local = worker.with_ownership(Some(owner.clone()));
    assert!(stop.target_turn.is_some());
    for only in [true, false] {
        let discovered = remote.discover_scheduled_page(&page, only).await.unwrap();
        assert!(discovered.page.items.iter().all(|item| item.dispatched));
        let discovered = local.discover_scheduled_page(&page, only).await.unwrap();
        assert!(discovered.page.items.iter().any(|item| item.interrupt));
    }
    leases.partition(true);
    let fallback = remote.discover_scheduled_page(&page, true).await.unwrap();
    assert_eq!(fallback.page.items.len(), 1);
    leases.partition(false);
    // The optional head query is stalled. Ownership must be read in parallel
    // and rechecked if we take over before that query returns.
    let reads = leases.reconciliation_reads();
    let discovery = remote.discover_scheduled(&page);
    tokio::pin!(discovery);
    assert!(futures_util::poll!(&mut discovery).is_pending());
    assert_eq!(leases.reconciliation_reads(), reads + 1);
    owner.begin_drain().await;
    owner.handoff(&held, async { Ok(()) }).await.unwrap();
    peer.acquire(&agent.id).await.unwrap().unwrap();
    let resumed = discovery.await.unwrap();
    assert!(resumed.heads_failed);
    assert!(resumed.page.items.iter().any(|item| item.interrupt));
    let next = remote.discover_scheduled_page(&page, true).await.unwrap();
    assert_eq!(next.page.items.len(), 1);
}
