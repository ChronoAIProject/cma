use cma_conversation_service::sandbox_scheduler_rules::{
    sandbox_active_id, sandbox_discovery_allowed, sandbox_drain_expired, sandbox_schedule_change, sandbox_schedule_wait,
    sandbox_task_outcome, sandbox_task_release, SandboxTaskKind, SandboxTaskOutcome,
    SandboxTaskOutput, SandboxTaskRelease, SandboxWait,
};
use vstd::prelude::*;

verus! {

pub fn check_sandbox_schedule_wait() {
    let full = sandbox_schedule_wait(8, 8, true);
    let reading = sandbox_schedule_wait(7, 8, true);
    let idle = sandbox_schedule_wait(7, 8, false);
    assert(full is ExecutionSlots && reading is Discovery && idle is IdleScan); // checks sandbox_schedule_wait_rule with sandbox_scheduler_rules_client::check_sandbox_schedule_wait in sandbox_scheduler_rules::records_slot_pressure_before_discovery
}

pub fn check_sandbox_discovery_allowed(active: usize, limit: usize, queued: usize, polling: bool) {
    let decision = sandbox_discovery_allowed(active, limit, queued, polling);
    let room = sandbox_discovery_allowed(7, 8, 0, false);
    let full = sandbox_discovery_allowed(8, 8, 0, false);
    let backlog = sandbox_discovery_allowed(7, 8, 1, false);
    let busy = sandbox_discovery_allowed(7, 8, 0, true);
    assert((decision <==> active < limit && queued == 0 && !polling) && room && !full && !backlog && !busy); // checks sandbox_discovery_allowed_rule with sandbox_scheduler_rules_client::check_sandbox_discovery_allowed in sandbox_scheduler_rules::reads_only_with_free_capacity_empty_queue_and_no_outstanding_read
}

pub fn check_sandbox_task_outcome(page: u16, error: u32, join_error: u64) {
    let complete = sandbox_task_outcome::<u16, u32, u64>(Ok(Ok(SandboxTaskOutput::Discovered(page))));
    let executed = sandbox_task_outcome::<u16, u32, u64>(Ok(Ok(SandboxTaskOutput::Completed)));
    let refused = sandbox_task_outcome::<u16, u32, u64>(Ok(Err(error)));
    let terminated = sandbox_task_outcome::<u16, u32, u64>(Err(join_error));
    assert(complete == SandboxTaskOutcome::ReplacePage(page) && executed is Finished && refused == SandboxTaskOutcome::WorkerError(error) && terminated == SandboxTaskOutcome::Terminated(join_error)); // checks sandbox_task_outcome_rule with sandbox_scheduler_rules_client::check_sandbox_task_outcome in sandbox_scheduler_rules::only_successful_discovery_replaces_the_queue
}

pub fn check_sandbox_task_release(id: u64) {
    let discovery = sandbox_task_release::<u64>(Some(SandboxTaskKind::Discover));
    let command = sandbox_task_release(Some(SandboxTaskKind::Command(id)));
    let unknown = sandbox_task_release::<u64>(None);
    assert(discovery is ClearDiscovery && command == SandboxTaskRelease::RemoveCommand(id) && unknown is Unknown); // checks sandbox_task_release_rule with sandbox_scheduler_rules_client::check_sandbox_task_release in sandbox_scheduler_rules::releases_only_the_registration_owned_by_the_finished_task
}

pub fn check_sandbox_schedule_change() {
    let open = sandbox_schedule_change(Some(false));
    let requested = sandbox_schedule_change(Some(true));
    let closed = sandbox_schedule_change(None);
    assert(open && !requested && !closed); // checks sandbox_schedule_change_rule with sandbox_scheduler_rules_client::check_sandbox_schedule_change in sandbox_scheduler_rules::stops_on_shutdown_or_channel_close
}

pub fn check_sandbox_drain_expired() {
    let complete = sandbox_drain_expired::<()>(Ok(()));
    let expired = sandbox_drain_expired(Err(()));
    assert(!complete && expired); // checks sandbox_drain_expired_rule with sandbox_scheduler_rules_client::check_sandbox_drain_expired in sandbox_scheduler_rules::aborts_remaining_tasks_only_after_timeout
}

pub fn check_sandbox_active_id() {
    proof {
        reveal_strlit("command");
        reveal_strlit("command-a");
        reveal_strlit("command-b");
    }
    let matching = sandbox_active_id("command-a", Some("command-a"));
    let different = sandbox_active_id("command-a", Some("command-b"));
    let prefix = sandbox_active_id("command", Some("command-a"));
    let absent = sandbox_active_id("command-a", None);
    assert(matching && !different && !prefix && !absent); // checks sandbox_active_id_rule with sandbox_scheduler_rules_client::check_sandbox_active_id in sandbox_scheduler_rules::only_the_complete_active_identifier_matches
}

}
