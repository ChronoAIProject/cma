use cma_sandbox_domain::turn_timeout::approval::resolution::ApprovalResolution;
use cma_sandbox_domain::turn_timeout::state::*;
use vstd::prelude::*;

verus! {

pub fn check_disposition(at: i64) {
    let terminal = TimeoutDisposition::Terminal { committed_at_ms: at, effect: TimeoutEffectState::Unknown };
    let armed = TimeoutDisposition::Armed.is_armed();
    let dormant = TimeoutDisposition::Dormant.is_armed();
    let ended = terminal.is_armed();
    assert(armed && !dormant && !ended); // checks timeout_armed_rule with turn_timeout_state_client::check_disposition in turn_timeout::state_changes_keep_the_original_order_and_times
    let waiting = TimeoutDisposition::Dormant.is_open();
    let closed = terminal.is_open();
    let superseded = TimeoutDisposition::Superseded.is_open();
    assert(waiting && !closed && !superseded); // checks timeout_open_rule with turn_timeout_state_client::check_disposition in turn_timeout::state_changes_keep_the_original_order_and_times
}

pub fn check_dispatch(at: i64) {
    let terminal = TimeoutDisposition::Terminal { committed_at_ms: at, effect: TimeoutEffectState::Unknown };
    let ended = timeout_blocks_dispatch(terminal, None);
    let retained = timeout_blocks_dispatch(TimeoutDisposition::Superseded, Some(1));
    let empty = timeout_blocks_dispatch(TimeoutDisposition::Superseded, Some(0));
    let armed = timeout_blocks_dispatch(TimeoutDisposition::Armed, Some(1));
    assert(ended && retained && !empty && !armed); // checks timeout_dispatch_rule with turn_timeout_state_client::check_dispatch in turn_timeout::state_changes_keep_the_original_order_and_times
    let open = approval_awaited(TimeoutDisposition::Armed, Some(true));
    let closed = approval_awaited(terminal, Some(true));
    let none = approval_awaited(TimeoutDisposition::Armed, None);
    assert(open && !closed && !none); // checks awaited_approval_rule with turn_timeout_state_client::check_dispatch in turn_timeout::state_changes_keep_the_original_order_and_times
}

pub fn check_admission(waiting: i64, deadline: i64) {
    let state = admitted_timeout(TurnTimeoutCause::ServiceDeadline, waiting, deadline);
    assert(state.revision == 1 && state.disposition is Armed && state.cause is ServiceDeadline && state.waiting_since_ms == waiting && state.observed_at_ms == waiting && state.deadline_at_ms == deadline); // checks admitted_timeout_rule with turn_timeout_state_client::check_admission in turn_timeout::admission_starts_at_revision_one_with_the_given_times
    let budget = admitted_approval(waiting);
    assert(budget.revision == 1 && budget.disposition is Dormant && budget.cause is ApprovalBudget && budget.waiting_since_ms == waiting && budget.observed_at_ms == waiting && budget.deadline_at_ms == waiting); // checks admitted_approval_rule with turn_timeout_state_client::check_admission in turn_timeout::admission_starts_at_revision_one_with_the_given_times
}

pub fn check_validity(state: TimeoutState, window: ApprovalWindow, version: u32, uuid: bool) {
    let matches = approval_window_matches(state, window);
    assert(matches && state.cause is ApprovalBudget && state.disposition is Armed ==> window.deadline_ms == Some(state.deadline_at_ms)); // checks approval_window_rule with turn_timeout_state_client::check_validity in turn_timeout::state_changes_keep_the_original_order_and_times
    let valid = timeout_state_valid(state, version, uuid, Some(window));
    let bare = timeout_state_valid(state, version, uuid, None);
    assert((valid || bare ==> version == 1 && uuid && state.revision <= 9_007_199_254_740_991 && state.waiting_since_ms <= state.deadline_at_ms) && (valid ==> matches) && (bare ==> state.cause is ServiceDeadline)); // checks timeout_state_rule with turn_timeout_state_client::check_validity in turn_timeout::state_changes_keep_the_original_order_and_times
}

pub fn check_changes(state: TimeoutState, expected: u64, now: i64) {
    let expired = expired_timeout(state, expected, now);
    assert(expired is Ok ==> state.disposition is Armed && expected == state.revision && expired->Ok_0.observed_at_ms >= state.deadline_at_ms && expired->Ok_0.observed_at_ms >= state.observed_at_ms && expired->Ok_0.revision == expected + 1 && expired->Ok_0.disposition is Terminal && expired->Ok_0.cause == state.cause); // checks expired_timeout_rule with turn_timeout_state_client::check_changes in turn_timeout::state_changes_keep_the_original_order_and_times
    let superseded = superseded_timeout(state, expected);
    assert(superseded is Ok ==> !(state.disposition is Terminal) && expected == state.revision && superseded->Ok_0.disposition is Superseded && superseded->Ok_0.deadline_at_ms == state.deadline_at_ms && superseded->Ok_0.observed_at_ms == state.observed_at_ms); // checks superseded_timeout_rule with turn_timeout_state_client::check_changes in turn_timeout::state_changes_keep_the_original_order_and_times
    let budget = approval_for_change(state, expected, Some(7u8));
    let missing = approval_for_change::<u8>(state, expected, None);
    assert(missing == Err::<u8, TurnTimeoutError>(TurnTimeoutError::Conflict) && (budget is Ok ==> budget->Ok_0 == 7 && expected == state.revision && state.cause is ApprovalBudget && !(state.disposition is Terminal))); // checks approval_custody_rule with turn_timeout_state_client::check_changes in turn_timeout::state_changes_keep_the_original_order_and_times
}

pub fn check_approval_change(state: TimeoutState, same: bool, window: ApprovalWindow, now: i64) {
    let next = state_after_approval_change(state, same, window, now);
    assert(next is Ok ==> next->Ok_0.observed_at_ms >= state.observed_at_ms && next->Ok_0.cause == state.cause && (!same && window.deadline_ms is Some ==> next->Ok_0.deadline_at_ms == window.deadline_ms->0 && next->Ok_0.disposition is Armed) && (!same && window.deadline_ms is None ==> next->Ok_0.disposition is Dormant) && (same && now <= state.observed_at_ms ==> next->Ok_0 == state)); // checks approval_change_rule with turn_timeout_state_client::check_approval_change in turn_timeout::state_changes_keep_the_original_order_and_times
    let approved = state_after_resolution(state, ApprovalResolution::Approved);
    let denied = state_after_resolution(state, ApprovalResolution::Denied);
    let expired = state_after_resolution(state, ApprovalResolution::Expired);
    let lost = state_after_resolution(state, ApprovalResolution::Disconnected);
    assert(approved == state && denied.cause is ApprovalDenied && expired.cause is ApprovalExpired && lost.cause is ApprovalDisconnected && denied.disposition is Armed && denied.deadline_at_ms == state.observed_at_ms); // checks approval_resolution_rule with turn_timeout_state_client::check_approval_change in turn_timeout::state_changes_keep_the_original_order_and_times
}

pub fn check_failures() {
    let service = timeout_failure(TurnTimeoutCause::ServiceDeadline);
    let budget = timeout_failure(TurnTimeoutCause::ApprovalBudget);
    let denied = timeout_failure(TurnTimeoutCause::ApprovalDenied);
    let expired = timeout_failure(TurnTimeoutCause::ApprovalExpired);
    let lost = timeout_failure(TurnTimeoutCause::ApprovalDisconnected);
    assert(service.0@ == "agent_turn_timeout"@ && budget.0@ == "approval_timeout"@ && denied.0@ == "approval_denied"@ && expired.0@ == "approval_expired"@ && lost.0@ == "approval_wait_disconnected"@); // checks timeout_failure_rule with turn_timeout_state_client::check_failures in turn_timeout::each_cause_keeps_its_public_failure
}

}
