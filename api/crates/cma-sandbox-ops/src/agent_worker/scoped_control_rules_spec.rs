verus! {

pub open spec fn scoped_agent_control_claim_rule(
    current: AgentControlLineage<'_>,
    claim: AgentControlLineage<'_>,
    operation: AgentControlKind,
    result: bool,
) -> bool {
    let held = (claim.owner@, claim.sandbox@, claim.workspace@, claim.worktree@, claim.status@);
    let live = (current.owner@, current.sandbox@, current.workspace@, current.worktree@, current.status@);
    let lifecycle = set![
        (AgentControlKind::Stop, "stopping"@),
        (AgentControlKind::Restart, "restarting"@),
        (AgentControlKind::Delete, "deleting"@),
    ];
    result == (held == live && lifecycle.contains((operation, claim.status@)))
}

pub open spec fn scoped_agent_control_slot_rule(
    slot: &str, agent: &str, operation_fence: u64, evidence_fence: u64, executing: bool, result: bool,
) -> bool {
    result == ((slot@, evidence_fence, executing) == (agent@, operation_fence, true))
}

pub open spec fn scoped_agent_control_parent_rule(
    operation: AgentControlKind,
    workspace: &str,
    sandbox: &str,
    result: StopDeleteParent,
) -> bool {
    let stop_workspace = set!["ready"@, "removing"@];
    let parent = set![
        (AgentControlKind::Stop, "active"@),
        (AgentControlKind::Stop, "provisioning"@),
        (AgentControlKind::Delete, "active"@),
    ];
    let invalid_workspace = operation == AgentControlKind::Stop && !stop_workspace.contains(workspace@);
    match result {
        StopDeleteParent::Superseded => invalid_workspace,
        StopDeleteParent::Dispatch => !invalid_workspace && parent.contains((operation, sandbox@)),
        StopDeleteParent::AwaitQuiescence => !invalid_workspace && !parent.contains((operation, sandbox@)),
    }
}

pub open spec fn scoped_agent_control_cutoff_rule(
    has_tracking: bool, now_ms: i64, operation_deadline_ms: i64, custody_deadline_ms: i64, result: i64,
) -> bool {
    (has_tracking && now_ms < operation_deadline_ms ==> result == operation_deadline_ms)
        && (!has_tracking || now_ms >= operation_deadline_ms ==> result == custody_deadline_ms)
}

pub open spec fn scoped_agent_control_context_rule(
    target: AgentControlTarget<'_>, observed: AgentControlContext<'_>, result: bool,
) -> bool {
    let actual_runtime = if observed.runtime.is_some() {
        let fields = observed.runtime.unwrap();
        Some((fields.0@, if fields.1.is_some() { Some(fields.1.unwrap()@) } else { None }, fields.2))
    } else {
        None
    };
    let actual_slot = (observed.workspace_name@, observed.worktree_name@, if observed.agent.is_some() { Some(observed.agent.unwrap()@) } else { None });
    result == (actual_runtime == Some((target.runtime@, Some(target.boot@), Some(target.generation)))
        && actual_slot == (target.workspace_name@, target.worktree_name@, Some(target.agent@)))
}

pub open spec fn scoped_agent_control_home_rule(expected: &str, observed: Option<&str>, result: bool) -> bool {
    result == (observed.is_some() && observed.unwrap()@ == expected@)
}

pub open spec fn scoped_control_binding_rule(
    target: &AgentControlTarget<'_>,
    observed: &AgentControlContext<'_>,
    expected_home: &str,
    home: Option<Option<&str>>,
    result: AgentControlBinding,
) -> bool {
    if !scoped_agent_control_context_rule(*target, *observed, true) {
        result is Refused
    } else if home.is_none() {
        result is ReadHome
    } else if scoped_agent_control_home_rule(expected_home, home->Some_0, true) {
        result is Matched
    } else {
        result is Refused
    }
}

pub open spec fn scoped_restart_route_rule(
    kind: cma_sandbox_domain::lease::MajorOpKind,
    phase: cma_sandbox_domain::lease::OpExecPhase,
    now: Option<i64>,
    deadline: i64,
    headroom: i64,
    result: ScopedAgentControlRoute,
) -> bool {
    let candidate = deadline as int - headroom as int;
    let cutoff = if candidate < i64::MIN { i64::MIN as int } else if candidate > i64::MAX { i64::MAX as int } else { candidate };
    if !(kind is RestartAgent) {
        result is StopOrDelete
    } else if phase is FencingRollback {
        result is ExistingRestartRollback
    } else {
        match now {
            None => result is ReadRestartClock,
            Some(now) => if now as int >= cutoff { result is ReserveRestartRollback } else { result is Restart },
        }
    }
}

pub open spec fn scoped_control_claim_read_rule(workspace_wait_revision: Option<u64>, result: bool) -> bool {
    result <==> workspace_wait_revision.is_none()
}

pub open spec fn scoped_control_claim_runtime_rule(
    binding: Option<(&str, Option<u64>, Option<&str>)>,
    result: Option<(&str, u64, &str)>,
) -> bool {
    match binding {
        Some((handle, Some(generation), Some(boot))) if generation > 0 && boot@.len() > 0 =>
            result matches Some((accepted_handle, accepted_generation, accepted_boot))
                && (accepted_handle@, accepted_generation, accepted_boot@) == (handle@, generation, boot@),
        _ => result.is_none(),
    }
}

pub open spec fn scoped_control_confirmation_rule(
    agent: Option<&str>,
    member: &str,
    epoch: u64,
    owner: Option<(&str, &str, u64)>,
    store: Option<bool>,
    result: ScopedControlConfirmation<'_>,
) -> bool {
    let owned = match (agent, owner) {
        (Some(id), Some((observed_agent, observed_member, observed_epoch))) =>
            (observed_agent@, observed_member@, observed_epoch) == (id@, member@, epoch),
        _ => false,
    };
    &&& (result is Superseded) <==> (agent.is_none() || (owned && store == Some(false)))
    &&& (result is StaleFence) <==> (agent.is_some() && !owned)
    &&& (result is ReadStore) <==> (owned && store.is_none())
    &&& (result matches ScopedControlConfirmation::ReadStore(id) ==> id@ == agent.unwrap()@)
    &&& (result is Applied) <==> (owned && store == Some(true))
}

pub open spec fn scoped_stop_delete_admission_rule(
    kind: cma_sandbox_domain::lease::MajorOpKind,
    phase: cma_sandbox_domain::lease::OpExecPhase,
    agent: &str,
    fence: u64,
    slot: Option<(&str, u64)>,
    result: ScopedStopDeleteAdmission,
) -> bool {
    let matched = (slot matches Some((id, observed_fence))
        && id@ == agent@
        && observed_fence == fence)
        && phase is Executing;
    &&& (result is TrackStop) <==> (matched && kind is StopAgent)
    &&& (result is Delete) <==> (matched && kind is DeleteAgent)
    &&& (result is Refuse) <==> (!matched || (!(kind is StopAgent) && !(kind is DeleteAgent)))
}

pub open spec fn scoped_stop_delete_budget_rule(
    has_tracking: bool, now: i64, original: i64, confirmed: i64, result: Option<u64>,
) -> bool {
    let deadline = if has_tracking && now < original { original } else { confirmed };
    let remaining = deadline as int - now as int;
    match result {
        None => remaining <= 0,
        Some(ms) => remaining > 0 && ms as int ==
            if remaining > i64::MAX as int { i64::MAX as int } else { remaining },
    }
}

pub open spec fn scoped_control_claim_route_rule(
    current: AgentControlLineage<'_>,
    claim: AgentControlLineage<'_>,
    kind: cma_sandbox_domain::lease::MajorOpKind,
    result: ScopedControlClaimRoute,
) -> bool {
    let operation = match kind {
        cma_sandbox_domain::lease::MajorOpKind::StopAgent => Some(AgentControlKind::Stop),
        cma_sandbox_domain::lease::MajorOpKind::RestartAgent => Some(AgentControlKind::Restart),
        cma_sandbox_domain::lease::MajorOpKind::DeleteAgent => Some(AgentControlKind::Delete),
        _ => None,
    };
    (result is Continue) <==> (operation matches Some(operation)
        && scoped_agent_control_claim_rule(current, claim, operation, true))
}

}
