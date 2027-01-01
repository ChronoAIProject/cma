use cma_sandbox_domain::agent::discovery::*;
use cma_sandbox_domain::agent::restart::*;
use cma_sandbox_domain::agent_operation::{AgentOperationDelivery, AgentOperationKind};
use cma_sandbox_domain::agent_setting_record::{agent_settings_validation_rule, AgentSettings};
use cma_sandbox_domain::first_message_shape::{first_message_text_matches, FirstMessageDelivery};
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::queued_message::QueuedAgentMessage;
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::store::AgentStopReason;
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_owner_restart() {
    let owner = AgentStopReason::Owner;
    let quiet = StoppedAgent {
        status: AgentStatus::Stopped, stop: Some(&owner), requested_stop: None, stopped_at: Some(10), updated_at: Some(10),
        was_ready: true, deleted: false, failed: false, queued: 0, first_message: Some(FirstMessageDelivery::Completed),
        operation: None, settled: true, active_turn: None, revision: 3, last_sequence: 7,
    };
    let left_open = StoppedAgent { active_turn: Some(6), ..quiet };
    let unsettled = StoppedAgent { settled: false, ..quiet };
    let plain = owner_restart(quiet, Some(10));
    let ended = owner_restart(left_open, Some(11));
    let early = owner_restart(quiet, Some(9));
    let refused = owner_restart(unsettled, Some(11));
    let ghost exact = plain == Some(RestartPlan { revision: 4, last_sequence: 7, interrupted: false })
        && ended == Some(RestartPlan { revision: 4, last_sequence: 8, interrupted: true }) && early is None && refused is None;
    assert(exact); // checks owner_restart_rule with owner_restart_client::check_owner_restart in owner_restart::only_a_settled_owner_stop_restarts
}

pub fn check_next_sequence() {
    let next = next_sequence(7);
    let full = next_sequence(u64::MAX);
    let ghost exact = next == Some(8u64) && full is None;
    assert(exact); // checks next_sequence_rule with owner_restart_client::check_next_sequence in owner_restart::a_full_log_takes_no_more_rows
}

pub fn check_open_message_turn() {
    let owner = AgentStopReason::Owner;
    let open = open_message_turn(AgentStatus::Stopped, Some(&owner), Some(FirstMessageDelivery::WriteConfirmed), Some(5), 9, None);
    let other = open_message_turn(AgentStatus::Stopped, Some(&owner), Some(FirstMessageDelivery::WriteConfirmed), Some(5), 9, Some(6));
    let ended = open_message_turn(AgentStatus::Stopped, Some(&owner), Some(FirstMessageDelivery::Completed), Some(5), 9, None);
    let ahead = open_message_turn(AgentStatus::Stopped, Some(&owner), Some(FirstMessageDelivery::WriteConfirmed), Some(5), 4, None);
    let ghost exact = open == Some(5u64) && other is None && ended is None && ahead is None;
    assert(exact); // checks open_message_turn_rule with owner_restart_client::check_open_message_turn in owner_restart::an_owner_stop_leaves_the_open_first_message
}

pub fn check_closed_turn() {
    let closed = require_closed_turn(None);
    let open = require_closed_turn(Some(3));
    let ghost exact = closed is Ok && open == Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.restart" });
    assert(exact); // checks closed_turn_rule with owner_restart_client::check_closed_turn in owner_restart::a_direct_restart_needs_a_closed_turn
}

pub fn check_named_turn() {
    let same = require_open_turn(Some(5), 5);
    let other = require_open_turn(Some(5), 6);
    let none = require_open_turn(None, 5);
    let ghost refusal = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.restart.first_message" });
    let ghost exact = same is Ok && other == refusal && none == refusal;
    assert(exact); // checks named_turn_rule with owner_restart_client::check_named_turn in owner_restart::an_interruption_names_the_open_turn
}

pub open spec fn waits_for_start(lease: &ActiveOpLease) -> bool {
    lease_facts(lease).1 is StartAgent && lease_facts(lease).2 == 4 && lease_facts(lease).7 is Executing
}

pub fn check_holdable_startup(free: &ActiveOpLease, claimed: &ActiveOpLease)
    requires
        waits_for_start(free), lease_facts(free).4 == "unclaimed"@,
        waits_for_start(claimed), lease_facts(claimed).4 != "unclaimed"@,
{
    let agent = StartingAgent { status: AgentStatus::Starting, stop: None, lease: Some(free), fence: 4, work_leased: false, cleanup_debts: 0 };
    let waits = holdable_startup(agent);
    let taken = holdable_startup(StartingAgent { lease: Some(claimed), ..agent });
    let newer = holdable_startup(StartingAgent { fence: 5, ..agent });
    let leased = holdable_startup(StartingAgent { work_leased: true, ..agent });
    let ghost exact = waits && !taken && !newer && !leased;
    assert(exact); // checks holdable_startup_rule with owner_restart_client::check_holdable_startup in owner_restart::only_an_unclaimed_startup_can_wait
}

pub fn check_startup_scope(free: &ActiveOpLease, sandbox: &str, foreign: &str)
    requires waits_for_start(free), lease_facts(free).4 == "unclaimed"@, sandbox@ != foreign@,
{
    let agent = StartingAgent { status: AgentStatus::Starting, stop: None, lease: Some(free), fence: 4, work_leased: false, cleanup_debts: 0 };
    let dirty = StartingAgent { cleanup_debts: 1, ..agent };
    let all = startup_included(StartupScope::All, dirty);
    let hidden = startup_included(StartupScope::Exclude(true), agent);
    let kept = startup_included(StartupScope::Exclude(true), dirty);
    let found = startup_included(StartupScope::Probe { wanted: sandbox, actual: sandbox }, agent);
    let missed = startup_included(StartupScope::Probe { wanted: sandbox, actual: foreign }, agent);
    let ghost exact = all && !hidden && kept && found && !missed;
    assert(exact); // checks startup_scope_rule with owner_restart_client::check_startup_scope in owner_restart::a_filter_hides_only_a_startup_that_can_wait
}

pub fn check_pending_operation() {
    let owner = AgentStopReason::Owner;
    let start = pending_operation(AgentStatus::Starting, None);
    let stopped = pending_operation(AgentStatus::Starting, Some(&owner));
    let delete = pending_operation(AgentStatus::Deleting, Some(&owner));
    let ready = pending_operation(AgentStatus::Ready, None);
    let ghost exact = start == Some(MajorOpKind::StartAgent) && stopped is None && delete == Some(MajorOpKind::DeleteAgent) && ready is None;
    assert(exact); // checks pending_operation_rule with owner_restart_client::check_pending_operation in owner_restart::each_control_status_waits_for_its_operation
}

pub fn check_pending_tasks(stop: &ActiveOpLease)
    requires lease_facts(stop).1 is StopAgent, lease_facts(stop).2 == 8,
{
    let agent = WaitingAgent { status: AgentStatus::Stopping, stop: None, lease: Some(stop), fence: 8, skill_admitted: true, first_message: Some(FirstMessageDelivery::Queued) };
    let stopping = pending_tasks(agent);
    let outdated = pending_tasks(WaitingAgent { fence: 9, ..agent });
    let ready = pending_tasks(WaitingAgent { status: AgentStatus::Ready, ..agent });
    let quiet = pending_tasks(WaitingAgent { status: AgentStatus::Ready, skill_admitted: false, first_message: None, ..agent });
    let ghost exact = stopping == Some(PendingTasks { operation: true, skill: false, first_message: false, controlled: true })
        && outdated is None && ready == Some(PendingTasks { operation: false, skill: true, first_message: true, controlled: false }) && quiet is None;
    assert(exact); // checks pending_tasks_rule with owner_restart_client::check_pending_tasks in owner_restart::an_agent_is_pending_for_its_own_tasks
}

pub fn check_connection_plan(id: &str, settings: &AgentSettings, empty: &[QueuedAgentMessage])
    requires
        first_message_text_matches(id, 512, true), empty@.len() == 0,
        agent_settings_validation_rule(settings, Ok::<(), SandboxModelError>(())),
{
    let agent = ConnectedAgent {
        status: AgentStatus::Ready, stop: None, lease: None, fence: 4, settled: true, conversation: Some(id), generation: Some(2),
        active_turn: None, queued: empty, first_message: None, operation: None, settings,
    };
    let idle = connection_plan(agent);
    let busy = connection_plan(ConnectedAgent { operation: Some((AgentOperationKind::UpdateSettings, AgentOperationDelivery::DispatchFenced)), ..agent });
    let gone = connection_plan(ConnectedAgent { status: AgentStatus::Stopped, ..agent });
    let ghost exact = idle == Some(ConnectionPlan { conversation: id, generation: 2, recoverable: true, active_work: false, takes_context: true })
        && busy == Some(ConnectionPlan { conversation: id, generation: 2, recoverable: true, active_work: true, takes_context: false }) && gone is None;
    assert(exact); // checks connection_plan_rule with owner_restart_client::check_connection_plan in owner_restart::a_live_agent_keeps_its_connection
}

} // verus!
