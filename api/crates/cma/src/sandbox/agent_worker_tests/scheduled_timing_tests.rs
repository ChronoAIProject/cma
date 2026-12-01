use super::*;

#[tokio::test(start_paused = true)]
async fn scheduled_timing_covers_continuation_reads_and_pacing_holds() {
    use crate::sandbox::agent_scheduler::DiagnosticOutput;

    let logs = DiagnosticOutput::default();
    let _subscriber =
        tracing::subscriber::set_default(logs.subscriber(true, "agent_scheduler_failure=debug"));
    let h = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = h.admit("scheduled-observation", vec![]).await;
    let store = fixture::Store::new(h.store.clone());
    let (_, coordinator) = owner().await;
    store.delay_read("get_agent", 1, Duration::from_millis(125));
    store.delay_read("get_agent", 2, Duration::from_millis(600));
    let worker = runner(&h, store, Some(coordinator));
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
    assert!(worker
        .run_scheduled_observed(&agent.id, h.now, &attempt)
        .await
        .unwrap());

    let held_agent = h.admit("scheduled-pacing-hold", vec![]).await;
    let (_, coordinator) = owner_with_pacing(true).await;
    let authority = coordinator.acquire(&held_agent.id).await.unwrap().unwrap();
    authority.register_receiver(Arc::new(Receiver)).unwrap();
    TransportAuthority::revoke(authority.as_ref());
    assert!(coordinator.handoff_background(&authority).await.is_err());
    let store = fixture::Store::new(h.store.clone());
    store.delay_read("get_agent", 1, Duration::from_millis(150));
    let worker = runner(&h, store.clone(), Some(coordinator));
    let held_attempt = LifecycleAttempt::new(Phase::Execution, Some(&held_agent.id));
    assert!(!worker
        .run_scheduled_observed(&held_agent.id, h.now, &held_attempt)
        .await
        .unwrap());
    assert_eq!(store.calls.lock().unwrap().get("claim_agent_work"), None);

    let events = logs.events();
    let fields = |attempt_id: uuid::Uuid, message: &str| {
        events
            .iter()
            .map(|event| &event["fields"])
            .find(|fields| {
                fields["attempt_id"] == attempt_id.to_string() && fields["message"] == message
            })
            .unwrap()
    };
    let read = fields(attempt.id(), "Agent scheduled continuation read completed");
    assert_eq!(read["continuation_index"], 1);
    assert_eq!(read["read_ms"], 600);
    let round = fields(attempt.id(), "Agent work attempt completed");
    assert_eq!(round["ownership_finish_ms"], 125);
    assert_eq!(round["total_ms"], 125);
    let completed = fields(attempt.id(), "Agent scheduled work completed");
    assert_eq!(completed["outcome"], "completed");
    assert_eq!(completed["continuation_ms"], 600);
    assert_eq!(completed["scheduled_ms"], 725);
    let held = fields(held_attempt.id(), "Agent scheduled work completed");
    assert_eq!(held["outcome"], "pacing_hold");
    assert_eq!(held["pacing_ms"], 150);
    assert_eq!(held["scheduled_ms"], 150);
    assert_eq!(held["continuation_ms"], 0);
}
