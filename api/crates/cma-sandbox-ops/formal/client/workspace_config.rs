use cma_sandbox_domain::status::WorkspaceStatus;
use cma_sandbox_ops::workspace_worker::{config_rules::*, execution_rules::*};

verus! {

pub fn check_scoped_workspace_claim_rule(requested: (&str, &str), claimed: (&str, &str), holder: Option<&str>, member: &str) {
    let valid = scoped_workspace_claim_matches(requested, claimed, holder, member);
    assert(valid ==> claimed.1@ == requested.1@ && holder.is_some() && holder.unwrap()@ == member@); // checks scoped_workspace_claim_rule with check_scoped_workspace_claim_rule in workspace_config::scoped_dispatch_requires_the_same_candidate_and_member
    let valid = scoped_workspace_claim_matches(("project", "parent"), ("project", "parent"), Some("worker"), "worker");
    assert(valid);
    let wrong = scoped_workspace_claim_matches(("project", "parent"), ("project", "other"), Some("worker"), "worker");
    assert(!wrong);
}

pub fn check_scoped_workspace_member_rule(original: &str, current: &str) {
    let valid = scoped_workspace_member_matches(original, current);
    assert(valid ==> original@ == current@); // checks scoped_workspace_member_rule with check_scoped_workspace_member_rule in workspace_config::scoped_dispatch_requires_the_same_candidate_and_member
    let valid = scoped_workspace_member_matches("worker", "worker");
    assert(valid);
    let wrong = scoped_workspace_member_matches("worker", "successor");
    assert(!wrong);
}

pub fn check_workspace_execution_pin_rule(pinned: bool, revision: u64) {
    let plan = workspace_execution_pin(pinned, revision);
    assert(match plan { WorkspaceExecutionPin::Save(next) => !pinned && next as int == revision as int + 1, _ => true }); // checks workspace_execution_pin_rule with check_workspace_execution_pin_rule in workspace_config::first_policy_pin_preserves_original_execution_and_refuses_foreign_claim
    let save = workspace_execution_pin(false, 7);
    assert(save == WorkspaceExecutionPin::Save(8));
    let retained = workspace_execution_pin(true, 7);
    assert(retained == WorkspaceExecutionPin::Retain);
    let overflow = workspace_execution_pin(false, u64::MAX);
    assert(overflow == WorkspaceExecutionPin::Overflow);
}

pub fn check_workspace_pending_interval_rule(retry: u128, custody: u128) {
    let interval = workspace_pending_interval(retry, custody);
    assert(interval == WorkspaceInterval::Original ==> retry <= custody); // checks workspace_pending_interval_rule with check_workspace_pending_interval_rule in workspace_config::pending_delay_preserves_subsecond_limits
    let ordinary = workspace_pending_interval(1, 2);
    assert(ordinary == WorkspaceInterval::Original);
    let early = workspace_pending_interval(3, 2);
    assert(early == WorkspaceInterval::Alternate);
}

pub fn check_workspace_execution_interval_rule(renewable: bool, current: u128, minimum: u128) {
    let interval = workspace_execution_interval(renewable, current, minimum);
    assert(interval == WorkspaceInterval::Alternate ==> !renewable && current < minimum); // checks workspace_execution_interval_rule with check_workspace_execution_interval_rule in workspace_config::worker_configuration_preserves_defaults_and_lease_order
    let scoped = workspace_execution_interval(true, 15, 1860);
    assert(scoped == WorkspaceInterval::Original);
    let ordinary = workspace_execution_interval(false, 900, 1860);
    assert(ordinary == WorkspaceInterval::Alternate);
}

pub fn check_workspace_replica_interval_rule(enabled: bool) {
    let interval = workspace_replica_interval(enabled);
    assert(interval == WorkspaceInterval::Alternate ==> enabled); // checks workspace_replica_interval_rule with check_workspace_replica_interval_rule in workspace_config::worker_configuration_preserves_defaults_and_lease_order
    let selected = workspace_replica_interval(true);
    assert(selected == WorkspaceInterval::Alternate);
    let disabled = workspace_replica_interval(false);
    assert(disabled == WorkspaceInterval::Original);
}

pub fn check_workspace_execution_route_rule(status: WorkspaceStatus) {
    let route = workspace_execution_route(status);
    assert(status != WorkspaceStatus::Ready ==> (
        (route == WorkspaceExecutionRoute::Initialize <==> status == WorkspaceStatus::Preparing)
        && (route == WorkspaceExecutionRoute::Remove <==> status == WorkspaceStatus::Removing)
    ));
    let ready = workspace_execution_route(WorkspaceStatus::Ready);
    assert(ready == WorkspaceExecutionRoute::Conflict); // checks workspace_execution_route_rule with check_workspace_execution_route_rule in workspace_config::execution_route_uses_the_original_workspace_status
    let removing = workspace_execution_route(WorkspaceStatus::Removing);
    assert(removing == WorkspaceExecutionRoute::Remove);
}

pub fn check_workspace_dispatch_outcomes_rule<E>(outcomes: &[Result<bool, E>]) {
    let selected = workspace_dispatch_outcomes(outcomes);
    let ghost first = match selected.1 {
        None => forall|i: int| 0 <= i < outcomes@.len() ==> (#[trigger] outcomes@[i]) is Ok,
        Some(index) => index < outcomes@.len() && outcomes@[index as int] is Err
            && (forall|i: int| 0 <= i < index ==> (#[trigger] outcomes@[i]) is Ok),
    };
    assert(first); // checks workspace_dispatch_outcomes_rule with check_workspace_dispatch_outcomes_rule in workspace_config::dispatch_keeps_the_page_order_and_the_first_store_error
    let empty: &[Result<bool, ()>] = &[];
    let empty_report = workspace_dispatch_outcomes(empty);
    assert(empty_report == (0usize, None));
    let mixed = &[Ok(false), Err(()), Ok(true), Err(()), Ok(true)];
    let report = workspace_dispatch_outcomes(mixed);
    reveal_with_fuel(workspace_completed_prefix, 6);
    assert(report == (2usize, Some(1usize)));
}

pub fn check_workspace_claim_execution_pin_rule(status: WorkspaceStatus) {
    let actual = workspace_claim_pins_execution(status);
    let preparing = workspace_claim_pins_execution(WorkspaceStatus::Preparing);
    let removing = workspace_claim_pins_execution(WorkspaceStatus::Removing);
    assert(preparing && !removing && (actual <==> status == WorkspaceStatus::Preparing)); // checks workspace_claim_execution_pin_rule with check_workspace_claim_execution_pin_rule in workspace_config::renewable_dispatch_pins_the_policy_under_the_original_claim
}

}
