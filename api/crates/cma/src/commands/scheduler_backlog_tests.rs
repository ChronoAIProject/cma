use super::*;

#[tokio::test(start_paused = true)]
async fn coalesced_progress_does_not_block_a_stop_terminal_or_retry_after_abort() {
    let probe = Arc::new(Probe::default());
    let mut work = ScheduledWork::new(probe.clone(), 8, true);
    let id = probe.put("cmd_stream", Behavior::Complete);
    let mut message = ScheduledAgentCommand {
        id: id.clone(),
        interrupt: false,
        pending_interrupt: None,
        dispatched: true,
        turn_wait_agent: None,
        reconcile_current: false,
        streaming_progress: true,
    };
    let stop = ScheduledAgentCommand {
        id: probe.put("cmd_stop", Behavior::Complete),
        interrupt: true,
        dispatched: false,
        streaming_progress: false,
        ..message.clone()
    };
    work.reconciliation.succeeded(&id, Instant::now());
    work.enqueue(vec![message.clone(), stop.clone()]);
    assert_eq!(work.queued.len(), 1);
    assert_eq!(work.queued.pop_front().unwrap().id, stop.id);
    message.streaming_progress = false;
    work.enqueue(vec![message.clone()]);
    assert_eq!(work.queued.pop_front().unwrap().id, id);
    work.reconciliation.failed(&id, Instant::now());
    message.streaming_progress = true;
    work.enqueue(vec![message]);
    assert_eq!(work.queued.pop_front().unwrap().id, id);
}

#[tokio::test(start_paused = true)]
async fn a_burst_of_stops_does_not_wait_behind_slow_messages_or_the_first_stop() {
    let probe = Arc::new(Probe::default());
    let held = Arc::new(Notify::new());
    for n in 0..8 {
        probe.put(&format!("message-{n}"), Behavior::Wait(held.clone()));
    }
    let mut work = ScheduledWork::new(probe.clone(), 8, false);
    let page = PageRequest {
        limit: PAGE_SIZE,
        cursor: None,
    };
    work.enqueue(probe.discover(&page, false).await.unwrap().items);
    work.fill_slots();
    settle().await;
    assert_eq!(probe.active.load(Ordering::SeqCst), 7);
    let mut stops = Vec::new();
    for n in 0..10 {
        let stop = probe.put(&format!("stop-{n}"), Behavior::Wait(held.clone()));
        probe.interrupts.lock().unwrap().insert(stop.clone());
        stops.push(stop);
        let controls = probe.discover(&page, true).await.unwrap().items;
        work.enqueue(controls);
        work.fill_slots();
        settle().await;
    }
    for (n, id) in stops.iter().enumerate() {
        assert_eq!(probe.count(id), usize::from(n < 4), "{id}");
    }
    assert_eq!(probe.peak.load(Ordering::SeqCst), 11);
    assert_eq!(work.queued.len(), 7);
    held.notify_waiters();
    while let Some(result) = work.tasks.join_next_with_id().await {
        work.completed(result);
    }
}

#[tokio::test]
async fn one_hundred_commands_share_available_slots_and_keep_fifo_within_each_class() {
    fill_backlog(50, 50).await;
    fill_backlog(0, 100).await;
}

async fn fill_backlog(ordinary: usize, interrupts: usize) {
    let probe = Arc::new(Probe::default());
    let mut work = ScheduledWork::new(probe.clone(), 8, false);
    let mut items = Vec::new();
    for i in 0..ordinary + interrupts {
        let id = probe.put(&format!("cmd_{i:03}"), Behavior::Complete);
        items.push(ScheduledAgentCommand {
            id,
            interrupt: i >= ordinary,
            pending_interrupt: None,
            dispatched: false,
            turn_wait_agent: None,
            reconcile_current: false,
            streaming_progress: false,
        });
    }
    let controls: BTreeSet<_> = items[ordinary..].iter().map(|row| row.id.clone()).collect();
    work.enqueue(items.clone());
    work.fill_slots();
    let first = work.in_flight.intersection(&controls).count();
    eprintln!(
        "ordinary={ordinary} interrupts={interrupts} first_wave={} first_wave_interrupts={first}",
        work.in_flight.len()
    );
    assert_eq!(work.in_flight.len(), 8);
    assert_eq!(first, if ordinary == 0 { 8 } else { 4 });
    assert_eq!(
        work.in_flight
            .intersection(&controls)
            .cloned()
            .collect::<Vec<_>>(),
        items[ordinary..ordinary + first]
            .iter()
            .map(|item| item.id.clone())
            .collect::<Vec<_>>()
    );
    while let Some(result) = work.tasks.join_next_with_id().await {
        work.completed(result);
        work.fill_slots();
    }
    assert!(items.iter().all(|item| probe.count(&item.id) == 1));
}

impl CommandScheduler {
    pub(crate) async fn assert_single_backlog_discovery(self, owned: bool) {
        let mut work = ScheduledWork::new(self.worker, self.concurrency, self.reconcile_pacing);
        work.pickup = self.pickup;
        work.enqueue(vec![ScheduledAgentCommand {
            id: AgentCommandId("already_queued".into()),
            interrupt: false,
            pending_interrupt: None,
            turn_wait_agent: None,
            dispatched: false,
            reconcile_current: false,
            streaming_progress: false,
        }]);
        assert!(!work.can_wake());
        work.tick(true).await;
        let result = work.tasks.join_next_with_id().await.unwrap();
        if owned {
            assert!(matches!(&result, Ok((_, Ok(TaskOutput::Controls(_, _))))));
        } else {
            assert!(matches!(
                &result,
                Ok((_, Ok(TaskOutput::Discovered(_, true))))
            ));
        }
        work.completed(result);
        assert!(work.tasks.is_empty());
    }
}
