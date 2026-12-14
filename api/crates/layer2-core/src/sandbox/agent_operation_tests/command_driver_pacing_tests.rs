use super::*;

#[tokio::test(start_paused = true)]
async fn worker_dispatched_cooldown_and_head_fallback_preserve_full_reconciliation() {
    for delay in [Duration::ZERO, Duration::from_secs(1)] {
        let (store, agent, parent) = fixture(AgentStatus::Ready).await;
        let admitted = admit(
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
        for timeout in [false, true] {
            uncertain.fail_reads.store(!timeout, Ordering::SeqCst);
            uncertain.head_timeout.store(timeout, Ordering::SeqCst);
            let discovery = worker.discover_scheduled(&page).await.unwrap();
            assert_eq!(discovery.heads_failed, !delay.is_zero());
            assert!(!discovery.page.items[0].reconcile_current);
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
                crate::now_rfc3339(),
            )
            .await
            .unwrap();
        assert_eq!(worker.run_scheduled(id).await.unwrap(), Duration::ZERO);
        assert_eq!(
            store.get_command(id).await.unwrap().unwrap().status,
            AgentResponseStatus::Completed
        );
        assert_eq!(worker.run_scheduled(id).await.unwrap(), Duration::ZERO);
        assert!(worker
            .discover_scheduled(&page)
            .await
            .unwrap()
            .page
            .items
            .is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn interrupt_lookahead_returns_the_pending_target_before_unrelated_head_io() {
    let (store, agent, parent) = fixture(AgentStatus::Ready).await;
    let source = admit(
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
    let stop = admit(&store, &current, &parent, "stop", AgentCommand::Interrupt).await;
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
}
