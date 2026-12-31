use cma_sandbox_ops::agent_worker::startup_publication::{
    first_ready_completion, startup_ready_committed,
};
use cma_sandbox_ops::agent_worker::startup_timing::StartupPhaseDurations;
use std::{cell::RefCell, time::Duration};
use tokio::time::Instant;

#[tokio::test(start_paused = true)]
async fn already_ready_does_not_take_phases_or_schedule() {
    let (sandbox, _) = super::runtime_authority_fixture();
    let mut agent = super::skill_cases::fixture_agent();
    let started = Instant::now();
    tokio::time::advance(Duration::from_millis(37)).await;

    for timestamp in [Some(""), Some("2026-09-05T00:00:00Z")] {
        agent.ready_at = timestamp.map(str::to_owned);
        assert!(!first_ready_completion(timestamp));
        startup_ready_committed(
            &agent,
            &sandbox,
            started,
            |_| panic!("a Ready Agent must keep its recorded startup phases"),
            |_, _, _, _| panic!("a Ready Agent must not schedule another completion"),
        );
    }

    agent.ready_at = None;
    assert!(first_ready_completion(None));
    let calls = RefCell::new(Vec::new());
    startup_ready_committed(
        &agent,
        &sandbox,
        started,
        |id| {
            assert_eq!(id, &agent.id);
            calls.borrow_mut().push("take phases");
            Some(StartupPhaseDurations {
                open_runtime_ms: Some(18),
                ..Default::default()
            })
        },
        |observed, ready, runtime, timing| {
            assert_eq!(observed.id, agent.id);
            assert_eq!(ready, "ordinary");
            assert_eq!(runtime, "unknown");
            assert_eq!(timing.publish_ready_ms, 37);
            assert_eq!(timing.startup_phases.unwrap().open_runtime_ms, Some(18));
            assert_eq!(timing.admission_ms, None);
            assert_eq!(timing.admitted_desktop, None);
            assert_eq!(timing.admitted_machine_included, None);
            calls.borrow_mut().push("schedule");
        },
    );
    assert_eq!(calls.into_inner(), ["take phases", "schedule"]);
}
