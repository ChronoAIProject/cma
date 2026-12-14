use super::*;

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
            dispatched: false,
            turn_wait_agent: None,
            reconcile_current: false,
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
            turn_wait_agent: None,
            dispatched: false,
            reconcile_current: false,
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
