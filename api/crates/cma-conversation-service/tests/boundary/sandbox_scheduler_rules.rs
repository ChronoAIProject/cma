use cma_conversation_service::sandbox_scheduler_rules::{
    sandbox_active_id, sandbox_discovery_allowed, sandbox_drain_expired, sandbox_schedule_change, sandbox_schedule_wait,
    sandbox_task_outcome, sandbox_task_release, SandboxTaskKind, SandboxTaskOutcome,
    SandboxTaskOutput, SandboxTaskRelease, SandboxWait,
};

#[test]
fn records_slot_pressure_before_discovery() {
    assert_eq!(sandbox_schedule_wait(8, 8, true), SandboxWait::ExecutionSlots);
    assert_eq!(sandbox_schedule_wait(7, 8, true), SandboxWait::Discovery);
    assert_eq!(sandbox_schedule_wait(7, 8, false), SandboxWait::IdleScan);
}

#[test]
fn reads_only_with_free_capacity_empty_queue_and_no_outstanding_read() {
    assert!(sandbox_discovery_allowed(7, 8, 0, false));
    assert!(!sandbox_discovery_allowed(8, 8, 0, false));
    assert!(!sandbox_discovery_allowed(0, 0, 0, false));
    assert!(!sandbox_discovery_allowed(7, 8, 1, false));
    assert!(!sandbox_discovery_allowed(7, 8, 0, true));
}

#[test]
fn only_successful_discovery_replaces_the_queue() {
    let page = (vec!["command-b", "command-c"], Some("next"));
    assert_eq!(
        sandbox_task_outcome::<_, &str, &str>(Ok(Ok(SandboxTaskOutput::Discovered(page.clone())))),
        SandboxTaskOutcome::ReplacePage(page)
    );
    assert_eq!(
        sandbox_task_outcome::<(), &str, &str>(Ok(Ok(SandboxTaskOutput::Completed))),
        SandboxTaskOutcome::Finished
    );
    assert_eq!(
        sandbox_task_outcome::<(), _, &str>(Ok(Err("store refused"))),
        SandboxTaskOutcome::WorkerError("store refused")
    );
    assert_eq!(
        sandbox_task_outcome::<(), &str, _>(Err("join terminated")),
        SandboxTaskOutcome::Terminated("join terminated")
    );
}

#[test]
fn releases_only_the_registration_owned_by_the_finished_task() {
    assert_eq!(
        sandbox_task_release::<&str>(Some(SandboxTaskKind::Discover)),
        SandboxTaskRelease::ClearDiscovery
    );
    assert_eq!(
        sandbox_task_release(Some(SandboxTaskKind::Command("command-b"))),
        SandboxTaskRelease::RemoveCommand("command-b")
    );
    assert_eq!(sandbox_task_release::<&str>(None), SandboxTaskRelease::Unknown);
}

#[test]
fn stops_on_shutdown_or_channel_close() {
    assert!(sandbox_schedule_change(Some(false)));
    assert!(!sandbox_schedule_change(Some(true)));
    assert!(!sandbox_schedule_change(None));
}

#[test]
fn aborts_remaining_tasks_only_after_timeout() {
    assert!(!sandbox_drain_expired::<&str>(Ok(())));
    assert!(sandbox_drain_expired(Err("elapsed")));
}

#[test]
fn only_the_complete_active_identifier_matches() {
    assert!(sandbox_active_id("command-a", Some("command-a")));
    assert!(!sandbox_active_id("command-a", Some("command-b")));
    assert!(!sandbox_active_id("command", Some("command-a")));
    assert!(!sandbox_active_id("command-a", None));
}
