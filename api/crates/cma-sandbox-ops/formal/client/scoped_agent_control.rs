use cma_sandbox_ops::agent_worker::scoped_control_rules::*;

verus! {

pub fn check_scoped_agent_control_claim_rule(current: AgentControlLineage<'_>, claim: AgentControlLineage<'_>, operation: AgentControlKind) {
    let ghost current_owner = current.owner@;
    let ghost claim_owner = claim.owner@;
    let ghost current_workspace = current.workspace@;
    let ghost claim_workspace = claim.workspace@;
    let matches = scoped_agent_control_claim_matches(current, claim, operation);
    assert(matches ==> current_owner == claim_owner && current_workspace == claim_workspace); // checks scoped_agent_control_claim_rule with check_scoped_agent_control_claim_rule in scoped_agent_control::control_claim_binds_original_lineage_and_intent
    let exact = scoped_agent_control_claim_matches(
        AgentControlLineage { owner: "owner", sandbox: "sandbox", workspace: "workspace", worktree: "tree", status: "stopping" },
        AgentControlLineage { owner: "owner", sandbox: "sandbox", workspace: "workspace", worktree: "tree", status: "stopping" },
        AgentControlKind::Stop,
    );
    assert(exact);
    let moved = scoped_agent_control_claim_matches(
        AgentControlLineage { owner: "other", sandbox: "sandbox", workspace: "workspace", worktree: "tree", status: "stopping" },
        AgentControlLineage { owner: "owner", sandbox: "sandbox", workspace: "workspace", worktree: "tree", status: "stopping" },
        AgentControlKind::Stop,
    );
    assert(!moved);
}

pub fn check_scoped_agent_control_slot_rule(slot: &str, agent: &str, operation_fence: u64, evidence_fence: u64, executing: bool) {
    let matches = scoped_agent_control_slot_matches(slot, agent, operation_fence, evidence_fence, executing);
    assert(matches ==> evidence_fence == operation_fence && slot@ == agent@ && executing); // checks scoped_agent_control_slot_rule with check_scoped_agent_control_slot_rule in scoped_agent_control::executing_control_requires_its_exact_slot_and_fence
    let exact = scoped_agent_control_slot_matches("agent", "agent", 3, 3, true);
    assert(exact);
    let stale = scoped_agent_control_slot_matches("agent", "agent", 3, 2, true);
    assert(!stale);
}

pub fn check_scoped_agent_control_parent_rule(operation: AgentControlKind, workspace: &str, sandbox: &str) {
    let action = stop_delete_parent_action(operation, workspace, sandbox);
    assert(action == StopDeleteParent::Dispatch && operation == AgentControlKind::Delete ==> sandbox@ == "active"@); // checks scoped_agent_control_parent_rule with check_scoped_agent_control_parent_rule in scoped_agent_control::stop_and_delete_use_their_own_parent_authority
    let bootstrap = stop_delete_parent_action(AgentControlKind::Stop, "removing", "provisioning");
    assert(bootstrap == StopDeleteParent::Dispatch);
    let invalid = stop_delete_parent_action(AgentControlKind::Stop, "preparing", "paused");
    assert(invalid == StopDeleteParent::Superseded);
    let delete = stop_delete_parent_action(AgentControlKind::Delete, "ready", "provisioning");
    assert(delete == StopDeleteParent::AwaitQuiescence);
}

pub fn check_scoped_agent_control_cutoff_rule(has_tracking: bool, now: i64, deadline: i64, custody: i64) {
    let cutoff = stop_delete_cutoff(has_tracking, now, deadline, custody);
    assert(now >= deadline ==> cutoff == custody); // checks scoped_agent_control_cutoff_rule with check_scoped_agent_control_cutoff_rule in scoped_agent_control::numbered_control_preserves_the_original_cutoff_boundary
    let initial = stop_delete_cutoff(true, 6, 7, 9);
    assert(initial == 7);
    let finality = stop_delete_cutoff(true, 7, 7, 9);
    assert(finality == 9);
    let untracked = stop_delete_cutoff(false, 6, 7, 9);
    assert(untracked == 9);
}

pub fn check_scoped_agent_control_context_rule(runtime: &str, boot: &str, expected: u64, observed: u64) {
    let matches = scoped_agent_control_context_matches(
        AgentControlTarget { runtime, boot, generation: expected, workspace_name: "workspace", worktree_name: "tree", agent: "agent" },
        AgentControlContext { runtime: Some((runtime, Some(boot), Some(observed))), workspace_name: "workspace", worktree_name: "tree", agent: Some("agent") },
    );
    assert(matches <==> expected == observed); // checks scoped_agent_control_context_rule with check_scoped_agent_control_context_rule in scoped_agent_control::control_targets_only_the_bound_runtime_and_worktree
    let exact = scoped_agent_control_context_matches(
        AgentControlTarget { runtime: "runtime", boot: "boot", generation: 4, workspace_name: "workspace", worktree_name: "tree", agent: "agent" },
        AgentControlContext { runtime: Some(("runtime", Some("boot"), Some(4))), workspace_name: "workspace", worktree_name: "tree", agent: Some("agent") },
    );
    assert(exact);
    let stale = scoped_agent_control_context_matches(
        AgentControlTarget { runtime: "runtime", boot: "boot", generation: 4, workspace_name: "workspace", worktree_name: "tree", agent: "agent" },
        AgentControlContext { runtime: Some(("runtime", Some("boot"), Some(3))), workspace_name: "workspace", worktree_name: "tree", agent: Some("agent") },
    );
    assert(!stale);
}

pub fn check_scoped_agent_control_home_rule(expected: &str, observed: Option<&str>) {
    let matched = scoped_agent_control_home_matches(expected, observed);
    assert(matched ==> observed.is_some() && observed.unwrap()@ == expected@); // checks scoped_agent_control_home_rule with check_scoped_agent_control_home_rule in scoped_agent_control::control_targets_only_the_bound_runtime_and_worktree
    let exact = scoped_agent_control_home_matches("home", Some("home"));
    assert(exact);
    let changed = scoped_agent_control_home_matches("home", Some("replacement"));
    assert(!changed);
}

pub fn check_scoped_control_binding_rule(
    target: &AgentControlTarget<'_>,
    observed: &AgentControlContext<'_>,
    expected: &str,
    home: Option<Option<&str>>,
) {
    let ghost same = match observed.runtime {
        Some((runtime, Some(boot), Some(generation))) =>
            runtime@ == target.runtime@ && boot@ == target.boot@ && generation == target.generation,
        _ => false,
    } && observed.workspace_name@ == target.workspace_name@
        && observed.worktree_name@ == target.worktree_name@
        && observed.agent.is_some() && observed.agent->Some_0@ == target.agent@;
    let ghost home_agrees = home.is_some() && home->Some_0.is_some() && home->Some_0->Some_0@ == expected@;
    let decision = scoped_control_binding(target, observed, expected, home);
    assert((decision is ReadHome <==> same && home.is_none()) && (decision is Matched <==> same && home_agrees)); // checks scoped_control_binding_rule with check_scoped_control_binding_rule in scoped_agent_control::binding_requires_runtime_then_original_home
}

pub fn check_scoped_restart_route_rule(
    kind: cma_sandbox_domain::lease::MajorOpKind,
    phase: cma_sandbox_domain::lease::OpExecPhase,
    now: Option<i64>,
    deadline: i64,
    headroom: i64,
) {
    let ghost wanted_cutoff = deadline as int - headroom as int;
    let ghost cutoff = if wanted_cutoff < i64::MIN { i64::MIN as int } else if wanted_cutoff > i64::MAX { i64::MAX as int } else { wanted_cutoff };
    let route = scoped_restart_route(kind, phase, now, deadline, headroom);
    assert((route is StopOrDelete <==> !(kind is RestartAgent)) && (route is ReadRestartClock <==> kind is RestartAgent && phase is Executing && now.is_none()) && (route is ReserveRestartRollback <==> kind is RestartAgent && phase is Executing && now.is_some() && now->Some_0 as int >= cutoff)); // checks scoped_restart_route_rule with check_scoped_restart_route_rule in scoped_agent_control::restart_route_keeps_fencing_and_cutoff_order
    let equal = scoped_restart_route(cma_sandbox_domain::lease::MajorOpKind::RestartAgent,
        cma_sandbox_domain::lease::OpExecPhase::Executing, Some(90), 100, 10);
    assert(equal is ReserveRestartRollback);
    let earlier = scoped_restart_route(cma_sandbox_domain::lease::MajorOpKind::RestartAgent,
        cma_sandbox_domain::lease::OpExecPhase::Executing, Some(89), 100, 10);
    assert(earlier is Restart);
    let fencing = scoped_restart_route(cma_sandbox_domain::lease::MajorOpKind::RestartAgent,
        cma_sandbox_domain::lease::OpExecPhase::FencingRollback, None, 100, 10);
    assert(fencing is ExistingRestartRollback);
}

}

verus! {

pub fn check_restart_reservation_retry_rule() {
    use cma_operation_runner::fenced_timeout::RollbackCause;
    use cma_sandbox_ops::agent_worker::restart_rules::{restart_reservation_retry, RestartReservationRetry};
    let clock = restart_reservation_retry(RollbackCause::Deadline, true, 10_000, 4_000, None);
    let effect_refused = restart_reservation_retry(RollbackCause::EffectRefused, true, 10_000, 4_000, None);
    let current = restart_reservation_retry(RollbackCause::Deadline, false, 10_000, 4_000, None);
    let exact = restart_reservation_retry(RollbackCause::Deadline, true, 10_000, 4_000, Some(6_000));
    let early = restart_reservation_retry(RollbackCause::Deadline, true, 10_000, 4_000, Some(4_000));
    let earlier = restart_reservation_retry(RollbackCause::Deadline, true, 10_000, 4_000, Some(3_999));
    let last = restart_reservation_retry(RollbackCause::Deadline, true, 10_000, 4_000, Some(5_999));
    let ghost expected = clock is ReadStoreClock && effect_refused is Return && current is Return
        && exact is Return && early == RestartReservationRetry::Wait(2_001) && earlier is Return
        && last == RestartReservationRetry::Wait(2);
    assert(expected); // checks restart_reservation_retry_rule with check_restart_reservation_retry_rule in scoped_agent_control::restart_rollback_bounds_reservation_and_stop
}

pub fn check_restart_stop_window_rule() {
    use cma_sandbox_ops::agent_worker::restart_rules::{restart_stop_window, RestartStopWindow};
    let expired = restart_stop_window(101, 101, 0);
    let exact = restart_stop_window(101, 100, 1_000_000);
    let shorter = restart_stop_window(101, 100, 999_999);
    let extreme = restart_stop_window(i64::MAX, i64::MIN, u128::MAX);
    let ghost expected = expired is AwaitQuiescence && exact == RestartStopWindow::Custody(1)
        && shorter is Configured && extreme == RestartStopWindow::Custody(i64::MAX as u64);
    assert(expected); // checks restart_stop_window_rule with check_restart_stop_window_rule in scoped_agent_control::restart_rollback_bounds_reservation_and_stop
}

}

verus! {

pub fn check_restart_rollback_reservation_rule() {
    use cma_operation_runner::fenced_timeout::{Confirmed, Outcome};
    use cma_sandbox_ops::agent_worker::restart_rules::restart_rollback_reservation;
    let applied = restart_rollback_reservation(Confirmed::Applied(Some(29u64)));
    let replayed = restart_rollback_reservation(Confirmed::Replayed(Some(41u64)));
    let absent = restart_rollback_reservation(Confirmed::Applied(None::<u64>));
    let displaced = restart_rollback_reservation::<u64>(Confirmed::Superseded);
    let stale = restart_rollback_reservation::<u64>(Confirmed::StaleFence);
    let ghost expected = applied == Ok(Some(29)) && replayed == Ok(Some(41))
        && absent == Ok(None) && displaced == Err(Outcome::Superseded)
        && stale == Err(Outcome::StaleFence);
    assert(expected); // checks restart_rollback_reservation_rule with check_restart_rollback_reservation_rule in scoped_agent_control::restart_rollback_replays_one_deadline_reservation_and_settles
}

pub fn check_restart_rollback_stop_result_rule() {
    use cma_sandbox_ops::agent_worker::restart_rules::{restart_rollback_stop_result, RestartRollbackStop};
    let reply = restart_rollback_stop_result::<u64, u64>(Some(Ok(29)));
    let stale = restart_rollback_stop_result::<u64, u64>(Some(Err(None)));
    let refused = restart_rollback_stop_result::<u64, u64>(Some(Err(Some(41))));
    let timeout = restart_rollback_stop_result::<u64, u64>(None);
    let ghost expected = (reply matches RestartRollbackStop::Validate(29))
        && stale is StaleFence && (refused matches RestartRollbackStop::Pending(Some(41)))
        && (timeout matches RestartRollbackStop::Pending(None));
    assert(expected); // checks restart_rollback_stop_result_rule with check_restart_rollback_stop_result_rule in scoped_agent_control::restart_rollback_replays_one_deadline_reservation_and_settles
}

}

verus! {

pub fn check_scoped_control_claim_read_rule() {
    let ordinary = scoped_control_claim_read(None);
    let waiting = scoped_control_claim_read(Some(0));
    assert(ordinary && !waiting); // checks scoped_control_claim_read_rule with check_scoped_control_claim_read_rule in scoped_agent_control::claim_requires_ordinary_work_and_original_runtime
}

pub fn check_scoped_control_claim_runtime_rule() {
    proof { reveal_strlit("boot"); reveal_strlit(""); }
    let exact = scoped_control_claim_runtime(Some(("handle", Some(7), Some("boot"))));
    let old = scoped_control_claim_runtime(Some(("handle", Some(0), Some("boot"))));
    let empty = scoped_control_claim_runtime(Some(("handle", Some(7), Some(""))));
    let missing = scoped_control_claim_runtime(Some(("handle", Some(7), None)));
    let ghost exact_fields = exact matches Some((handle, generation, boot))
        && handle@ == "handle"@ && generation == 7 && boot@ == "boot"@;
    assert(exact_fields && old.is_none() && empty.is_none() && missing.is_none()); // checks scoped_control_claim_runtime_rule with check_scoped_control_claim_runtime_rule in scoped_agent_control::claim_requires_ordinary_work_and_original_runtime
}

pub fn check_scoped_control_confirmation_rule() {
    let owned = scoped_control_confirmation(Some("agent"), "member", 2, Some(("agent", "member", 2)), None);
    let displaced = scoped_control_confirmation(Some("agent"), "member", 2, Some(("agent", "wrong", 2)), Some(true));
    let wrong_epoch = scoped_control_confirmation(Some("agent"), "member", 2, Some(("agent", "member", 1)), None);
    let wrong_agent = scoped_control_confirmation(Some("agent"), "member", 2, Some(("other", "member", 2)), None);
    let applied = scoped_control_confirmation(Some("agent"), "member", 2, Some(("agent", "member", 2)), Some(true));
    let lost = scoped_control_confirmation(Some("agent"), "member", 2, Some(("agent", "member", 2)), Some(false));
    let ghost expected = (owned matches ScopedControlConfirmation::ReadStore(id) && id@ == "agent"@)
        && displaced is StaleFence && wrong_epoch is StaleFence && wrong_agent is StaleFence
        && applied is Applied && lost is Superseded;
    assert(expected); // checks scoped_control_confirmation_rule with check_scoped_control_confirmation_rule in scoped_agent_control::control_confirmation_binds_original_owner_before_readback
}

}

verus! {

pub fn check_scoped_stop_delete_admission_rule() {
    use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

    let stop = scoped_stop_delete_admission(
        MajorOpKind::StopAgent, OpExecPhase::Executing, "agent", 7, Some(("agent", 7)),
    );
    let delete = scoped_stop_delete_admission(
        MajorOpKind::DeleteAgent, OpExecPhase::Executing, "agent", 7, Some(("agent", 7)),
    );
    let wrong_fence = scoped_stop_delete_admission(
        MajorOpKind::StopAgent, OpExecPhase::Executing, "agent", 7, Some(("agent", 6)),
    );
    let wrong_phase = scoped_stop_delete_admission(
        MajorOpKind::DeleteAgent, OpExecPhase::FencingRollback, "agent", 7, Some(("agent", 7)),
    );
    let unrelated = scoped_stop_delete_admission(
        MajorOpKind::RestartAgent, OpExecPhase::Executing, "agent", 7, Some(("agent", 7)),
    );
    let wrong_slot = scoped_stop_delete_admission(
        MajorOpKind::StopAgent, OpExecPhase::Executing, "agent", 7, Some(("other", 7)),
    );
    let ghost expected = stop is TrackStop && delete is Delete && wrong_fence is Refuse
        && wrong_phase is Refuse && unrelated is Refuse && wrong_slot is Refuse;
    assert(expected); // checks scoped_stop_delete_admission_rule with check_scoped_stop_delete_admission_rule in scoped_agent_control::stop_delete_admission_requires_exact_executing_slot
}

pub fn check_scoped_stop_delete_budget_rule() {
    let initial_budget = scoped_stop_delete_budget(true, 9, 10, 20);
    let untracked = scoped_stop_delete_budget(false, 9, 10, 20);
    let receiver = scoped_stop_delete_budget(true, 10, 10, 20);
    let expired = scoped_stop_delete_budget(true, 20, 10, 20);
    let saturated = scoped_stop_delete_budget(false, i64::MIN, 0, i64::MAX);
    assert(initial_budget == Some(1) && untracked == Some(11) && receiver == Some(10) && expired.is_none() && saturated == Some(i64::MAX as u64)); // checks scoped_stop_delete_budget_rule with check_scoped_stop_delete_budget_rule in scoped_agent_control::stop_delete_budget_switches_to_confirmed_custody
}

}

verus! {

pub fn check_scoped_control_claim_route_rule() {
    use cma_sandbox_domain::lease::MajorOpKind;

    let stopping = AgentControlLineage {
        owner: "owner", sandbox: "sandbox", workspace: "workspace", worktree: "tree", status: "stopping",
    };
    let stopped = AgentControlLineage {
        owner: "owner", sandbox: "sandbox", workspace: "workspace", worktree: "tree", status: "restarting",
    };
    let foreign = AgentControlLineage {
        owner: "other", sandbox: "sandbox", workspace: "workspace", worktree: "tree", status: "stopping",
    };
    let stop = scoped_control_claim_route(stopping, stopping, MajorOpKind::StopAgent);
    let rollback = scoped_control_claim_route(stopped, stopped, MajorOpKind::RestartAgent);
    let wrong = scoped_control_claim_route(stopping, stopping, MajorOpKind::DeleteAgent);
    let unrelated = scoped_control_claim_route(stopping, stopping, MajorOpKind::StartAgent);
    let moved = scoped_control_claim_route(foreign, stopping, MajorOpKind::StopAgent);
    let ghost expected = stop is Continue && rollback is Continue && wrong is Superseded
        && unrelated is Superseded && moved is Superseded;
    assert(expected); // checks scoped_control_claim_route_rule with check_scoped_control_claim_route_rule in scoped_agent_control::stop_delete_dispatch_preserves_original_request_and_effect_order
}

}
