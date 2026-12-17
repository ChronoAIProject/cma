use super::*;

#[tokio::test(start_paused = true)]
async fn scheduled_timing_covers_continuation_reads_and_pacing_holds() {
    use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};
    use crate::sandbox::agent_scheduler::DiagnosticOutput;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::sandbox::agent_worker_tests::startup_scheduling_tests::install_memory_startup;

    fn route(
        owner: &Arc<OwnershipCoordinator>,
        agent: &Agent,
    ) -> (DispatchRouting, ScopedCandidate<AgentId>) {
        let router = Arc::new(ShardRouter::new(owner.instance_id.clone()));
        let now = tokio::time::Instant::now();
        router
            .replace_membership(&owner.subscribe_membership().borrow(), now)
            .unwrap();
        let routing = DispatchRouting::new(owner.clone(), router);
        let candidate = {
            let view = routing.snapshot(now).unwrap();
            let scope = view.work_scope().unwrap();
            ScopedCandidate {
                id: agent.id.clone(),
                sandbox_id: agent.sandbox_id.clone(),
                shard_id: layer2_core::sandbox_shard_id(agent.sandbox_id.as_str()),
                placement_revision: scope.placement_revision,
            }
        };
        (routing, candidate)
    }

    let logs = DiagnosticOutput::default();
    // Include the capture subscriber when another test first registers a shared callsite.
    let _other_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let _subscriber =
        tracing::subscriber::set_default(logs.subscriber(true, "agent_scheduler_failure=debug"));
    let h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = h.admit("scheduled-observation", vec![]).await;
    let now = SystemTime::now();
    let store = fixture::Store::new(h.store.clone());
    let (ownership, coordinator) = owner().await;
    ownership.set_parent(agent.id.clone(), agent.sandbox_id.clone());
    let (routing, candidate) = route(&coordinator, &agent);
    // Ready attachment reads the Agent first. Delay the later ownership read.
    store.delay_read("get_agent", 2, Duration::from_millis(125));
    h.registry.install_ownership(coordinator.clone());
    let worker = runner(&h, store.clone(), Some(coordinator));
    install_memory_startup(&worker, h.store.clone());
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
    assert_eq!(
        worker
            .run_scheduled_outcome_in(&candidate, now, &attempt, &routing)
            .await
            .unwrap(),
        ScheduleOutcome::Completed
    );
    assert_eq!(h.stored(&agent.id).await.status, AgentStatus::Ready);
    let next_read = store.calls.lock().unwrap()["get_agent"] + 1;
    store.delay_read("get_agent", next_read, Duration::from_millis(600));
    let continuation = LifecycleAttempt::new(Phase::Execution, Some(&agent.id))
        .with_workspace_wait_revision(agent.revision);
    assert_eq!(
        worker
            .run_scheduled_outcome_in(&candidate, now, &continuation, &routing)
            .await
            .unwrap(),
        ScheduleOutcome::WorkspaceWaitRetrySuperseded
    );

    let next_read = store.calls.lock().unwrap()["get_agent"] + 1;
    store.fail(
        "get_agent",
        next_read,
        SandboxStoreError::Unavailable("workspace wait observation".into()),
    );
    let unavailable = LifecycleAttempt::new(Phase::Execution, Some(&agent.id))
        .with_workspace_wait_revision(agent.revision);
    let failure = worker
        .run_scheduled_outcome_in(&candidate, now, &unavailable, &routing)
        .await
        .unwrap_err();
    assert_eq!(failure.observation.origin, Origin::ContinuationRead);
    assert_eq!(
        failure.observation.cause_class,
        CauseClass::StoreUnavailable
    );
    assert_eq!(failure.observation.continuation_index, 1);

    let held_agent = h.admit("scheduled-pacing-hold", vec![]).await;
    let (ownership, coordinator) = owner_with_pacing(true).await;
    ownership.set_parent(held_agent.id.clone(), held_agent.sandbox_id.clone());
    let (routing, candidate) = route(&coordinator, &held_agent);
    let authority = coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: held_agent.id.clone(),
            sandbox_id: held_agent.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    authority.register_receiver(Arc::new(Receiver)).unwrap();
    TransportAuthority::revoke(authority.as_ref());
    assert!(coordinator.handoff_background(&authority).await.is_err());
    let store = fixture::Store::new(h.store.clone());
    store.delay_read("get_agent", 1, Duration::from_millis(150));
    let worker = runner(&h, store.clone(), Some(coordinator));
    install_memory_startup(&worker, h.store.clone());
    let held_attempt = LifecycleAttempt::new(Phase::Execution, Some(&held_agent.id));
    assert_eq!(
        worker
            .run_scheduled_outcome_in(&candidate, SystemTime::now(), &held_attempt, &routing)
            .await
            .unwrap(),
        ScheduleOutcome::Idle
    );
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
    let read = fields(
        continuation.id(),
        "Agent scheduled continuation read completed",
    );
    assert_eq!(read["continuation_index"], 1);
    assert_eq!(read["read_ms"], 600);
    let round = fields(attempt.id(), "Agent work attempt completed");
    assert_eq!(round["ownership_finish_ms"], 125);
    assert_eq!(round["total_ms"], 125);
    let completed = fields(attempt.id(), "Agent scheduled work completed");
    assert_eq!(completed["outcome"], "completed");
    assert_eq!(completed["continuation_ms"], 0);
    assert_eq!(completed["scheduled_ms"], 125);
    let continued = fields(continuation.id(), "Agent scheduled work completed");
    assert_eq!(continued["outcome"], "workspace_wait_retry_superseded");
    assert_eq!(continued["continuation_ms"], 600);
    assert_eq!(continued["scheduled_ms"], 600);
    let held = fields(held_attempt.id(), "Agent scheduled work completed");
    assert_eq!(held["outcome"], "pacing_hold");
    assert_eq!(held["pacing_ms"], 150);
    assert_eq!(held["scheduled_ms"], 150);
    assert_eq!(held["continuation_ms"], 0);
}
