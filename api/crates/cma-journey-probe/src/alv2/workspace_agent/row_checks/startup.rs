use super::*;

pub(super) fn agent_started(e: &Evidence<'_>) -> Check {
    let (agent, child, command) = startup_identity(e, Stage::Settled)?;
    let before = actual::primary(e, Domain::M, Stage::Before)?;
    let mongo = actual::primary(e, Domain::M, Stage::Settled)?;
    let runtime = actual::primary(e, Domain::R, Stage::Settled)?;
    let mongo_after = actual::ids(mongo, "command_ids")?;
    let mongo_before = actual::ids(before, "command_ids")?;
    let worktrees = actual::ids(runtime, "live_worktree_ids")?;
    let sessions = actual::ids(runtime, "session_ids")?;
    require(
        actual::id(mongo, "agent_state")?.as_str() == "ready"
            && actual::ids(mongo, "agent_ids")?.contains(agent)
            && !mongo_before.contains(command)
            && mongo_after.difference(&mongo_before).copied().eq([command])
            && worktrees.iter().copied().eq([child])
            && sessions.len() == 1
            && actual::number(runtime, "session_new_count")? == 1,
        "original_agent_worktree_and_command",
    )?;
    actual::event_matches(e, "agent_ready", mongo, "startup_identity")
}

pub(super) fn startup_identity<'a>(
    e: &'a Evidence<'_>,
    stage: Stage,
) -> Result<(&'a Id, &'a Id, &'a Id), Rejection> {
    let subject = e.subject(SubjectRole::Primary)?;
    let mongo = actual::primary(e, Domain::M, stage)?;
    let identity = actual::tuple(mongo, "startup_identity")?;
    let [agent, child, command] = identity.as_slice() else {
        return Err(Rejection::Contradicted("startup_identity"));
    };
    let worktree = e.subject(SubjectRole::Child)?;
    require(
        *agent == &subject.resource_ref
            && *child == &worktree.resource_ref
            && worktree.parent_ref.as_ref() == Some(&subject.subject_ref)
            && worktree.owner_ref == subject.owner_ref,
        "startup_identity",
    )?;
    Ok((*agent, *child, *command))
}

pub(super) fn startup_rollback(e: &Evidence<'_>, variant: &str) -> Check {
    let preempted = matches!(variant, "starting_delete" | "starting_parent_retire");
    e.flag_is("original_starting_observed", true)?;
    e.count_is("residual_worktree_count", 0)?;
    e.count_is("residual_slot_pid_count", 0)?;
    e.count_is("stuck_operation_count", 0)?;
    let (state, disposition) = if preempted {
        ("deleted", "interrupted")
    } else {
        ("failed", "failed")
    };
    e.state_is("final_state", state)?;
    e.state_is("first_command_state", disposition)?;
    let (agent, child, command) = startup_identity(e, Stage::Before)?;
    let initial = actual::primary(e, Domain::M, Stage::Before)?;
    let terminal = actual::primary(e, Domain::M, Stage::Terminal)?;
    let settled = actual::primary(e, Domain::M, Stage::Settled)?;
    let runtime = actual::primary(e, Domain::R, Stage::Terminal)?;
    let followup = actual::primary(e, Domain::R, Stage::Followup)?;
    require(
        actual::id(initial, "agent_state")?.as_str() == "starting"
            && actual::ids(initial, "command_ids")?.contains(command)
            && actual::ids(settled, "command_ids")?.contains(command)
            && !actual::ids(settled, "unfinished_command_ids")?.contains(command)
            && actual::id(settled, "agent_state")?.as_str() == state,
        "original_starting_agent",
    )?;
    let outcome = Id::new(disposition).expect("canonical command state");
    require(
        actual::tuple(terminal, "first_command_settlement")? == [command, &outcome],
        "original_first_command_settled",
    )?;
    let terminal_event = if preempted {
        "terminal"
    } else {
        "rollback_commit"
    };
    actual::event_matches(e, terminal_event, terminal, "first_command_settlement")?;
    actual::event_matches(e, terminal_event, terminal, "agent_state")?;
    actual::event_matches(e, "physical_quiescence", runtime, "startup_quiescence")?;
    require(
        actual::tuple(runtime, "startup_quiescence")? == [agent, child]
            && actual::number(runtime, "live_pid_count")? == 0
            && !actual::ids(runtime, "live_worktree_ids")?.contains(child)
            && actual::number(followup, "live_pid_count")? == 0
            && !actual::ids(followup, "live_worktree_ids")?.contains(child),
        "startup_physical_quiescence",
    )?;
    if preempted {
        let target = if variant == "starting_parent_retire" {
            parent_retirement(e)?;
            e.subject(SubjectRole::AffectedOperation)?
        } else {
            e.subject(SubjectRole::Primary)?
        };
        preemption_timing(e, initial, terminal, target, variant)?;
        physical_before_terminal(e)
    } else {
        require(
            e.interval("e2e", "dispatch", "rollback_commit")? <= 60_000_000_000,
            "agent_start_cap",
        )?;
        rollback_order(e)
    }
}

fn preemption_timing(
    e: &Evidence<'_>,
    starting: &Reconcile,
    terminal: &Reconcile,
    target: &Subject,
    variant: &str,
) -> Check {
    let start = e.subject(SubjectRole::Primary)?;
    let startup = observe(start.operation_ref.as_ref(), "startup_operation")?;
    actual::runner_event(e, "start_dispatch", startup)?;
    for fact in ["startup_identity", "agent_state", "preemptor_identity"] {
        actual::event_matches(e, "preemptor_admitted", starting, fact)?;
    }
    actual::event_matches(e, "terminal", terminal, "preemptor_identity")?;
    let admission = actual::tuple(starting, "preemptor_identity")?;
    let [kind, resource, operation] = admission.as_slice() else {
        return Err(Rejection::Contradicted("preemptor_identity"));
    };
    let parent_retire = variant == "starting_parent_retire";
    let expected_kind = if parent_retire {
        "retire_sandbox"
    } else {
        "delete_agent"
    };
    require(
        *resource == &target.resource_ref
            && kind.as_str() == expected_kind
            && *operation != startup
            && (!parent_retire || target.operation_ref.as_ref() == Some(*operation))
            && actual::tuple(terminal, "preemptor_identity")? == admission,
        "preemptor_identity",
    )?;
    actual::runner_event(e, "preemptor_dispatch", operation)?;
    let dispatch = e.event("preemptor_dispatch")?;
    let dispatched = observe(
        e.result.sample.facts.get("preemptor_dispatch_identity"),
        "preemptor_dispatch_identity",
    )?;
    let FactValue::Array(ids) = &dispatched.value else {
        return Err(Rejection::Contradicted("preemptor_dispatch_identity"));
    };
    let [FactItem::Id(kind), FactItem::Id(resource), FactItem::Id(operation)] = ids.as_slice()
    else {
        return Err(Rejection::Contradicted("preemptor_dispatch_identity"));
    };
    require(
        dispatched.witness == dispatch.witness && admission == [kind, resource, operation],
        "preemptor_dispatch_identity",
    )?;
    for (start, end) in [
        ("start_dispatch", "preemptor_dispatch"),
        ("preemptor_dispatch", "preemptor_admitted"),
        ("preemptor_admitted", "physical_quiescence"),
    ] {
        let elapsed = sample_latency(&e.event(start)?.at, &e.event(end)?.at, e.clocks)
            .map_err(|_| Rejection::Contradicted("preemptor_order"))?;
        verdict(elapsed.strictly_ordered(), "preemptor_order")?;
    }
    require(
        e.interval("delete_to_deleted", "preemptor_dispatch", "terminal")? <= 3_000_000_000,
        "delete_to_deleted",
    )
}

pub(super) fn parent_retirement(e: &Evidence<'_>) -> Check {
    let agent = e.subject(SubjectRole::Primary)?;
    let parent = e.subject(SubjectRole::AffectedOperation)?;
    require(
        agent.parent_ref.as_ref() == Some(&parent.subject_ref)
            && agent.owner_ref == parent.owner_ref,
        "parent_retirement_scope",
    )?;
    let before = actual::record(e, parent, Domain::M, Stage::Before)?;
    let settled = actual::record(e, parent, Domain::M, Stage::Settled)?;
    let expected = actual::ids(before, "expected_debt_ids")?;
    require(
        !expected.is_empty()
            && expected == actual::ids(settled, "expected_debt_ids")?
            && expected == actual::ids(settled, "settled_debt_ids")?
            && actual::ids(settled, "unsettled_debt_ids")?.is_empty()
            && actual::ids(settled, "dead_letter_ids")?.is_empty()
            && actual::id(settled, "sandbox_state")?.as_str() == "retired",
        "parent_retirement_obligations",
    )?;
    for (domain, key) in [
        (Domain::R, "live_agent_home_ids"),
        (Domain::K, "pvc_ids"),
        (Domain::K, "pod_ids"),
        (Domain::N, "active_key_ids"),
        (Domain::G, "active_binding_ids"),
    ] {
        let record = actual::record(e, parent, domain, Stage::Followup)?;
        require(
            actual::ids(record, key)?.is_empty(),
            "parent_retirement_residue",
        )?;
    }
    Ok(())
}
