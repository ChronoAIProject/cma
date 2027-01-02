use cma_operation_runner::fenced_timeout::{
    control_helper_rules::*, stop_settlement_rules::StopReason,
};
use cma_sandbox_domain::{
    first_message_shape::FirstMessageDelivery,
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus, WorkspaceStatus},
};
use vstd::prelude::*;

verus! {

pub fn check_control_claim() {
    let expected = ControlAgentIdentity {
        owner: "owner", sandbox: "sandbox", workspace: "workspace", worktree: "tree",
        status: AgentStatus::Stopping,
    };
    let observed = ControlAgentIdentity {
        owner: "owner", sandbox: "sandbox", workspace: "workspace", worktree: "tree",
        status: AgentStatus::Stopping,
    };
    let wrong_kind = control_claim_matches(expected, observed, MajorOpKind::RestartAgent);
    assert(!wrong_kind); // checks control_claim_matches_rule with control_helper_client::check_control_claim in fenced_timeout::control_helper::claim_and_slot_refuse_mismatched_authority
}

pub fn check_control_slot() {
    let prior = control_slot_matches("agent", 9, OpExecPhase::Executing, Some(("agent", 8)));
    assert(!prior); // checks control_slot_matches_rule with control_helper_client::check_control_slot in fenced_timeout::control_helper::claim_and_slot_refuse_mismatched_authority
    let exact = control_slot_matches("agent", 9, OpExecPhase::Executing, Some(("agent", 9)));
    assert(exact);
    let undispatched = control_slot_matches("agent", 9, OpExecPhase::Executing, None);
    assert(!undispatched);
}

pub fn check_control_receiver() {
    let expected = ControlReceiver {
        workspace: "workspace", worktree: "tree", agent: "agent", runtime: "runtime",
        boot: "boot", generation: 4, home: "home",
    };
    let row = ObservedControlReceiver {
        workspace: "workspace", worktree: "tree", assigned_agent: Some("agent"),
        runtime: Some(("runtime", Some("boot"), Some(4))), home: None,
        workspace_status: WorkspaceStatus::Ready, sandbox_status: SandboxStatus::Active,
    };
    let read = control_receiver(&expected, &row);
    assert(read is ReadHome); // checks control_receiver_rule with control_helper_client::check_control_receiver in fenced_timeout::control_helper::receiver_checks_the_original_home_before_parent_status
    let missing = control_receiver(&expected, &ObservedControlReceiver {
        home: Some(None), ..row
    });
    assert(missing is Superseded);
}

pub fn check_confirmed_lease(original: &ActiveOpLease) {
    let withdrawn = confirmed_control_lease(original, Some(None));
    assert(withdrawn is None); // checks confirmed_control_lease_rule with control_helper_client::check_confirmed_lease in fenced_timeout::control_helper::lease_watch_and_normalized_agent_preserve_custody_order
    let untracked = confirmed_control_lease(original, None);
    assert(untracked == Some(original));
    let observed = confirmed_control_lease(original, Some(Some(original)));
    assert(observed == Some(original));
}

pub fn check_renewed_agent(held: &ActiveOpLease) {
    let missing = renewed_control_agent(None, held, None, &4u8, &4u8, |one: &u8, other: &u8|
        -> (same: bool) ensures same == (*one == *other) { *one == *other });
    assert(!missing); // checks renewed_control_agent_rule with control_helper_client::check_renewed_agent in fenced_timeout::control_helper::lease_watch_and_normalized_agent_preserve_custody_order
    let record = &4u8;
    let same = |one: &u8, other: &u8| -> (same: bool)
        ensures same == (*one == *other)
    { *one == *other };
    assert(same.ensures((record, record), true));
    assert(comparison_equal((record, record), same));
    let exact = renewed_control_agent(Some(held), held, Some(held), record, record, same);
    assert(exact);
    let changed = renewed_control_agent(Some(held), held, None, &4u8, &5u8, |one: &u8, other: &u8|
        -> (same: bool) ensures same == (*one == *other) { *one == *other });
    assert(!changed);
}

pub fn check_owner_stop_entry() {
    let active = owner_stop_entry(MajorOpKind::StopAgent, OpExecPhase::Executing, AgentStatus::Stopping, Some(3), true);
    assert(!active); // checks owner_stop_entry_rule with control_helper_client::check_owner_stop_entry in fenced_timeout::control_helper::stop_entry_requires_an_idle_agent_and_exact_snapshot
    let idle = owner_stop_entry(MajorOpKind::StopAgent, OpExecPhase::Executing, AgentStatus::Stopping, None, true);
    assert(idle);
}

pub fn check_undispatched_stop(held: &ActiveOpLease) {
    let changed = undispatched_stop_entry(true, AgentStatus::Stopping, 4, 5, Some(held), held,
        |_: &ActiveOpLease, _: &ActiveOpLease| -> (same: bool) ensures same { true });
    assert(!changed); // checks undispatched_stop_entry_rule with control_helper_client::check_undispatched_stop in fenced_timeout::control_helper::stop_entry_requires_an_idle_agent_and_exact_snapshot
    let absent = undispatched_stop_entry(true, AgentStatus::Stopping, 5, 5, None, held,
        |_: &ActiveOpLease, _: &ActiveOpLease| -> (same: bool) ensures same { true });
    assert(!absent);
}

pub fn check_owner_turn() {
    let other = owner_turn(AgentStatus::Stopping, Some(StopReason::Other), Some(MajorOpKind::StopAgent), Some(3));
    assert(other is None); // checks owner_turn_rule with control_helper_client::check_owner_turn in fenced_timeout::control_helper::owner_stop_settles_only_the_captured_turn_and_orders_logs
    let captured = owner_turn(AgentStatus::Stopping, Some(StopReason::Owner), Some(MajorOpKind::StopAgent), Some(3));
    assert(captured == Some(3));
}

pub fn check_interrupted_first_message() {
    let terminal = interrupted_first_message(FirstMessageDelivery::Completed, Some(3), 3);
    assert(!terminal); // checks interrupted_first_message_rule with control_helper_client::check_interrupted_first_message in fenced_timeout::control_helper::owner_stop_settles_only_the_captured_turn_and_orders_logs
    let selected = interrupted_first_message(FirstMessageDelivery::ExecutionObserved, Some(3), 3);
    assert(selected);
}

pub fn check_owner_stop_logs() {
    let publish = owner_stop_logs(Some((3, 11u8)), Some(Some(15u8)));
    assert(publish matches OwnerStopLogs::Publish { interruption, following_message } && interruption == 11u8 && following_message == Some(15u8)); // checks owner_stop_logs_rule with control_helper_client::check_owner_stop_logs in fenced_timeout::control_helper::owner_stop_settles_only_the_captured_turn_and_orders_logs
    let settle = owner_stop_logs(Some((3, 11u8)), None);
    assert(settle matches OwnerStopLogs::SettleFirst { turn, interrupted } && turn == 3 && interrupted == 11u8);
}

pub fn check_stop_acknowledgement() {
    let wrong = stop_acknowledgement_step(None::<u8>, Some(true), Some(Some(("id", "id"))));
    assert(wrong is Refuse);
    proof { reveal_strlit(""); }
    let blank = stop_acknowledgement_step(Some(4u8), Some(true), Some(Some((" ", ""))));
    assert(blank is Refuse); // checks stop_acknowledgement_step_rule with control_helper_client::check_stop_acknowledgement in fenced_timeout::control_helper::stop_acknowledgement_retains_original_nonblank_conversation
    proof { reveal_strlit("id"); }
    let retained = stop_acknowledgement_step(Some(4u8), Some(true), Some(Some((" id ", "id"))));
    assert(retained matches StopAcknowledgementStep::Retain(id) && id@ == " id "@);
}

pub fn check_control_tracking() {
    let absent = control_tracking::<u8, u8, u8>(None, Some(Ok(8)));
    assert(absent is Untracked); // checks control_tracking_rule with control_helper_client::check_control_tracking in fenced_timeout::control_helper::tracking_retains_the_exact_watch
    let observed_watch = control_tracking(Some(&3u8), Some(Ok::<u8, u8>(8)));
    assert(observed_watch matches ControlTracking::Tracked(watch) && watch == 8);
}

pub fn check_restart_request_lease() {
    let zero = restart_request_lease(MajorOpKind::RestartAgent, OpExecPhase::Executing, 9, 0);
    assert(!zero); // checks restart_request_lease_rule with control_helper_client::check_restart_request_lease in fenced_timeout::control_helper::restart_requires_the_original_fence_and_source
    let takeover = restart_request_lease(MajorOpKind::RestartAgent, OpExecPhase::Executing, 9, 7);
    assert(takeover);
}

pub fn check_claimed_restart_source() {
    proof { reveal_strlit(""); reveal_strlit("source"); }
    let blank = claimed_restart_source(
        AgentStatus::Restarting, MajorOpKind::RestartAgent, Some(&3u8), Some(true), Some(""), Some(true),
    );
    assert(blank is Refuse); // checks claimed_restart_source_rule with control_helper_client::check_claimed_restart_source in fenced_timeout::control_helper::restart_requires_the_original_fence_and_source
    let pending = claimed_restart_source(
        AgentStatus::Restarting, MajorOpKind::RestartAgent, Some(&3u8), Some(true), Some("source"), None,
    );
    assert(pending matches ClaimedRestartSource::CheckPredecessor(source) && source == &3u8);
}

pub fn check_claimed_restart_work(lease: &ActiveOpLease) {
    let facts = ClaimedRestartObservations {
        acceptance: Some(Some(&3u8)), lease: Some(Some(lease)),
        source: Some(None::<&u8>), open: Some(Some(&4u8)), ledger: Some(true),
    };
    let missing = claimed_restart_work(AgentStatus::Restarting, None::<&u8>, &facts);
    assert(missing is Corrupt); // checks claimed_restart_work_rule with control_helper_client::check_claimed_restart_work in fenced_timeout::control_helper::restart_work_carries_actual_records_in_order
    let confirmed = claimed_restart_work(AgentStatus::Restarting, None::<&u8>, &ClaimedRestartObservations {
        source: Some(Some(&5u8)), ..facts
    });
    assert(confirmed matches ClaimedRestartWork::Confirmed(acceptance, held, open)
        && acceptance == &3u8 && held == lease && open == Some(&4u8));
}

proof fn renewed_control_agent_has_one_answer<'a, A, F: FnOnce(&'a A, &'a A) -> bool>(
    persisted: Option<&ActiveOpLease>, held: &ActiveOpLease, earlier: Option<&ActiveOpLease>,
    current: &'a A, expected: &'a A, equal: F, one: bool, other: bool,
)
    requires
        control_comparison((current, expected), equal),
        renewed_control_agent_rule(persisted, held, earlier, current, expected, equal, one),
        renewed_control_agent_rule(persisted, held, earlier, current, expected, equal, other),
    ensures one == other,
{}

proof fn undispatched_stop_entry_has_one_answer<'a, F: FnOnce(&'a ActiveOpLease, &'a ActiveOpLease) -> bool>(
    qualified: bool, status: AgentStatus, revision: u64, expected: u64,
    observed: Option<&'a ActiveOpLease>, lease: &'a ActiveOpLease, equal: F, one: bool, other: bool,
)
    requires
        observed matches Some(stored) ==> control_comparison((stored, lease), equal),
        undispatched_stop_entry_rule(qualified, status, revision, expected, observed, lease, equal, one),
        undispatched_stop_entry_rule(qualified, status, revision, expected, observed, lease, equal, other),
    ensures one == other,
{}

}
