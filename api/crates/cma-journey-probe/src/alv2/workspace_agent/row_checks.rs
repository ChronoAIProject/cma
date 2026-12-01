use super::{
    assessment::{latency_check, verdict, Evidence},
    authority as actual,
    catalog::Mark,
    predicates::{observe, require, Check, Rejection},
};
use crate::alv2::{evidence::sample_latency, reconcile, types::*};

pub(super) fn check(e: &Evidence<'_>, case: &PlanCase, offset_ms: Option<u64>) -> Check {
    let variant = case.variant.as_str();
    if case.class == CaseClass::Conformance {
        return replay(e);
    }
    if let Some(offset) = offset_ms {
        let (key, start, end) = match case.row_id {
            Row::Row812 => ("recreate_gap", "delete_returned", "replacement_dispatch"),
            Row::Row813 => ("starting_overlap", "start_dispatch", "preemptor_admitted"),
            _ => ("stop_gap", "first_prompt_admitted", "stop_dispatch"),
        };
        let observed = e.interval(key, start, end)?;
        require(
            observed.abs_diff(u128::from(offset) * 1_000_000)
                <= case.scenario_offset_tolerance_ns.get(),
            key,
        )?;
    }
    match variant {
        "workspace_create_empty" | "workspace_create_small_repo" => {
            e.state_is("final_state", "ready")?;
            workspace_created(e)
        }
        "workspace_setup_failure" => {
            let Some(FactValue::Int(code)) = e.fact("setup_exit_code") else {
                return Err(Rejection::Missing("setup_exit_code"));
            };
            require(code.get() != 0, "setup_exit_code")?;
            e.flag_is("failed_final_path_present", false)?;
            e.state_is("final_state", "failed")?;
            authority_state(e, "workspace_state", "failed")?;
            let workspace = &e.subject(SubjectRole::Primary)?.resource_ref;
            let runtime = actual::primary(e, Domain::R, Stage::Settled)?;
            let exit_code = actual::field(runtime, "setup_exit_code")?;
            require(
                exit_code.value == FactValue::Int(*code)
                    && !actual::ids(runtime, "live_workspace_ids")?.contains(workspace),
                "failed_workspace_cleanup",
            )
        }
        "workspace_delete_active" => {
            workspace_removed(e)?;
            physical_before_terminal(e)?;
            workspace_cleanup(e)
        }
        "workspace_delete_paused" | "workspace_offline_removal" => {
            workspace_removed(e)?;
            offline_workspace(e)
        }
        "workspace_namesake_active" | "workspace_namesake_paused" => {
            workspace_removed(e)?;
            if variant.ends_with("_paused") {
                offline_workspace(e)?;
            } else {
                physical_before_terminal(e)?;
            }
            workspace_namesake(e)
        }
        "agent_start" => {
            e.state_is("final_state", "ready")?;
            e.count_is("opened_session_count", 1)?;
            e.count_is("first_command_count", 1)?;
            agent_started(e)
        }
        "agent_start_failure"
        | "agent_start_timeout"
        | "starting_delete"
        | "starting_parent_retire" => startup_rollback(e, variant),
        "turn_admit" => {
            e.count_is("command_effect_count", 1)?;
            turn_admitted(e)
        }
        "turn_interrupt" | "turn_mid_tool_interrupt" => turn_interrupt(e, variant),
        "turn_revive_timeout" => {
            e.state_is("revive_timeout_command_state", "failed")?;
            authority_state(e, "sandbox_state", "paused")?;
            authority_state(e, "command_state", "failed")?;
            let mongo = actual::primary(e, Domain::M, Stage::Terminal)?;
            let turn = actual::tuple(mongo, "turn_identity")?;
            let primary = e.subject(SubjectRole::Primary)?;
            require(
                turn.first().copied() == primary.operation_ref.as_ref(),
                "parked_command_identity",
            )?;
            actual::event_matches(e, "rollback_commit", mongo, "command_state")?;
            rollback_order(e)
        }
        "agent_stop" | "stop_background_activity" | "stop_first_100ms" | "stop_first_200ms" => {
            stopped(e, variant)
        }
        "agent_restart" => {
            e.state_is("agent_state_after", "ready")?;
            authority_state(e, "agent_state", "ready")?;
            retained_context(e)
        }
        "restart_timeout" => {
            e.state_is("agent_state_after", "stopped")?;
            authority_state(e, "agent_state", "stopped")?;
            require(e.ns("e2e")? <= 45_000_000_000, "restart_cap")?;
            rollback_order(e)
        }
        "agent_delete" | "delete_bound_agent" | "delete_agent_paused" => {
            e.state_is("agent_state_after", "deleted")?;
            authority_state(e, "agent_state", "deleted")?;
            if variant == "delete_agent_paused" {
                tombstone(e, "agent_ids")
            } else {
                physical_before_terminal(e)?;
                if variant == "delete_bound_agent" {
                    gateway(e)?;
                }
                Ok(())
            }
        }
        _ => Err(Rejection::Contradicted("unknown_workspace_agent_case")),
    }
}

fn authority_state(e: &Evidence<'_>, field: &'static str, expected: &str) -> Check {
    let record = observe(
        e.record(SubjectRole::Primary, Domain::M, Stage::Settled),
        field,
    )?;
    let state = observe(record.facts.get(field), field)?;
    require(
        matches!(&state.value, FactValue::Id(value) if value.as_str() == expected),
        field,
    )
}

fn workspace_removed(e: &Evidence<'_>) -> Check {
    e.state_is("final_state", "removed")?;
    e.count_is("stuck_removing_count", 0)?;
    authority_state(e, "workspace_state", "removed")?;
    let workspace = &e.subject(SubjectRole::Primary)?.resource_ref;
    let before = actual::primary(e, Domain::M, Stage::Before)?;
    let settled = actual::primary(e, Domain::M, Stage::Settled)?;
    verdict(
        reconcile::unique_effect(
            before,
            settled,
            "workspace_ids",
            &[],
            std::slice::from_ref(workspace),
        ),
        "removed_workspace_lineage",
    )
}

fn workspace_created(e: &Evidence<'_>) -> Check {
    let subject = e.subject(SubjectRole::Primary)?;
    let operation = observe(subject.operation_ref.as_ref(), "workspace_create_operation")?;
    actual::runner_event(e, "dispatch", operation)?;
    let before = actual::primary(e, Domain::M, Stage::Before)?;
    let settled = actual::primary(e, Domain::M, Stage::Settled)?;
    let runtime = actual::primary(e, Domain::R, Stage::Settled)?;
    require(
        actual::id(settled, "workspace_state")?.as_str() == "ready"
            && actual::ids(runtime, "live_workspace_ids")?.contains(&subject.resource_ref),
        "created_workspace_lineage",
    )?;
    verdict(
        reconcile::unique_effect(
            before,
            settled,
            "workspace_ids",
            std::slice::from_ref(&subject.resource_ref),
            &[],
        ),
        "created_workspace_lineage",
    )
}

fn tombstone(e: &Evidence<'_>, resource_inventory: &'static str) -> Check {
    let subject = e.subject(SubjectRole::Primary)?;
    let operation = observe(subject.operation_ref.as_ref(), "removal_operation")?;
    let terminal = actual::primary(e, Domain::M, Stage::Terminal)?;
    let settled = actual::primary(e, Domain::M, Stage::Settled)?;
    let followup = actual::primary(e, Domain::M, Stage::Followup)?;
    let tombstone = actual::tuple(terminal, "offline_tombstone_effect")?;
    let [resource, removal, tombstone_id] = tombstone.as_slice() else {
        return Err(Rejection::Contradicted("offline_tombstone_effect"));
    };
    require(
        *resource == &subject.resource_ref
            && *removal == operation
            && actual::ids(terminal, "tombstone_ids")?.contains(tombstone_id)
            && !actual::ids(followup, "tombstone_ids")?.contains(tombstone_id)
            && !actual::ids(settled, resource_inventory)?.contains(resource),
        "lineage_tombstone_consumed",
    )?;
    let runtime = actual::primary(e, Domain::R, Stage::Settled)?;
    require(
        actual::number(runtime, "offline_runtime_rpc_count")? == 0,
        "offline_runtime_rpc_count",
    )?;
    require(
        actual::number(settled, "offline_revive_count")? == 0,
        "offline_revive_count",
    )?;
    actual::event_matches(e, "terminal", terminal, "offline_tombstone_effect")
}

fn offline_workspace(e: &Evidence<'_>) -> Check {
    e.count_is("offline_runtime_rpc_count", 0)?;
    e.count_is("offline_revive_count", 0)?;
    e.flag_is("old_directory_present_after_revive", false)?;
    tombstone(e, "workspace_ids")?;
    workspace_cleanup(e)
}

fn workspace_cleanup(e: &Evidence<'_>) -> Check {
    let original = e.subject(SubjectRole::Primary)?;
    let operation = observe(original.operation_ref.as_ref(), "removal_operation")?;
    let cleanup = actual::primary(e, Domain::R, Stage::Followup)?;
    require(
        actual::tuple(cleanup, "workspace_cleanup_lineage")? == [&original.resource_ref, operation],
        "cleanup_targets_old_lineage",
    )?;
    require(
        !actual::ids(cleanup, "live_workspace_ids")?.contains(&original.resource_ref),
        "old_directory_absent_after_cleanup",
    )
}

fn workspace_namesake(e: &Evidence<'_>) -> Check {
    let original = e.subject(SubjectRole::Primary)?;
    let replacement = e.subject(SubjectRole::Replacement)?;
    let old = &original.resource_ref;
    let new = &replacement.resource_ref;
    require(
        old != new
            && original.owner_ref == replacement.owner_ref
            && observe(e.id("old_workspace_ref"), "old_workspace_ref")? == old.as_str()
            && observe(e.id("new_workspace_ref"), "new_workspace_ref")? == new.as_str(),
        "distinct_workspace_lineage",
    )?;
    let removal = observe(original.operation_ref.as_ref(), "removal_operation")?;
    let creation = observe(replacement.operation_ref.as_ref(), "replacement_operation")?;
    require(removal != creation, "distinct_workspace_lineage")?;
    actual::runner_event(e, "delete_returned", removal)?;
    actual::runner_event(e, "replacement_dispatch", creation)?;
    require(
        e.interval("recreate_gap", "delete_returned", "replacement_dispatch")? < 100_000_000,
        "recreate_gap",
    )?;
    workspace_cleanup(e)?;
    e.flag_is("new_directory_present_after_sweep", true)?;
    let mongo = actual::record(e, replacement, Domain::M, Stage::Settled)?;
    require(
        actual::id(mongo, "workspace_state")?.as_str() == "ready"
            && actual::ids(mongo, "workspace_ids")?.contains(new),
        "replacement_workspace_ready",
    )?;
    let before = actual::record(e, replacement, Domain::R, Stage::Settled)?;
    let after = actual::record(e, replacement, Domain::R, Stage::Followup)?;
    require(
        actual::ids(before, "live_workspace_ids")?.contains(new)
            && actual::ids(after, "live_workspace_ids")?.contains(new),
        "replacement_directory_present",
    )?;
    let marker = actual::id(before, "marker_sha256")?;
    require(
        Sha::new(marker.as_str()).is_ok()
            && marker == actual::id(after, "marker_sha256")?
            && observe(e.id("new_marker_sha256_before"), "new_marker_sha256_before")?
                == marker.as_str()
            && observe(e.id("new_marker_sha256_after"), "new_marker_sha256_after")?
                == marker.as_str(),
        "replacement_marker_preserved",
    )
}

fn agent_started(e: &Evidence<'_>) -> Check {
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

fn startup_identity<'a>(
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

fn startup_rollback(e: &Evidence<'_>, variant: &str) -> Check {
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
        actual::event_matches(e, "preemptor_admitted", initial, "startup_identity")?;
        let start = e.subject(SubjectRole::Primary)?;
        actual::runner_event(
            e,
            "start_dispatch",
            observe(start.operation_ref.as_ref(), "startup_operation")?,
        )?;
        require(
            e.interval("delete_to_deleted", "preemptor_admitted", "terminal")? <= 3_000_000_000,
            "delete_to_deleted",
        )?;
        if variant == "starting_parent_retire" {
            parent_retirement(e)?;
        }
        physical_before_terminal(e)
    } else {
        require(
            e.interval("e2e", "dispatch", "rollback_commit")? <= 60_000_000_000,
            "agent_start_cap",
        )?;
        rollback_order(e)
    }
}

fn parent_retirement(e: &Evidence<'_>) -> Check {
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

fn turn_admitted(e: &Evidence<'_>) -> Check {
    let primary = e.subject(SubjectRole::Primary)?;
    let command = observe(primary.operation_ref.as_ref(), "turn_command")?;
    let before = actual::primary(e, Domain::M, Stage::Before)?;
    let settled = actual::primary(e, Domain::M, Stage::Settled)?;
    let turn = actual::tuple(settled, "turn_identity")?;
    let commands_before = actual::ids(before, "command_ids")?;
    let commands_after = actual::ids(settled, "command_ids")?;
    require(
        turn.len() == 3
            && turn[0] == command
            && turn[1] == &primary.resource_ref
            && commands_after
                .difference(&commands_before)
                .copied()
                .eq([command]),
        "original_turn_command",
    )?;
    actual::runner_event(e, "dispatch", command)?;
    actual::runner_event(e, "durable_admitted", command)?;
    let observed = e.event("durable_admitted")?;
    let joined = actual::tuple(settled, "admission_receipt")?;
    require(
        joined == [command, &primary.resource_ref]
            && observed.witness.artifact.sha256.as_str()
                == actual::id(settled, "admission_receipt_sha256")?.as_str(),
        "durable_admission_receipt",
    )
}

fn turn_interrupt(e: &Evidence<'_>, variant: &str) -> Check {
    e.count_is("command_effect_count", 1)?;
    e.count_is("interrupted_event_count", 1)?;
    e.count_is("tool_pid_count_after", 0)?;
    e.count_is("post_cutoff_tokens", 0)?;
    e.state_is("agent_state_after", "ready")?;
    authority_state(e, "agent_state", "ready")?;
    e.flag_is("same_session", true)?;
    e.flag_is("next_response_ok", true)?;
    let target = observe(e.id("target_turn_ref"), "target_turn_ref")?;
    require(
        e.event("turn_interrupted")?
            .witness
            .artifact
            .locator
            .as_ref()
            .is_some_and(|id| id.as_str() == target),
        "target_turn_ref",
    )?;
    let subject = e.subject(SubjectRole::Primary)?;
    let cancellation = observe(subject.operation_ref.as_ref(), "turn_cancellation")?;
    let before = actual::primary(e, Domain::M, Stage::Before)?;
    let terminal = actual::primary(e, Domain::M, Stage::Terminal)?;
    let after = actual::primary(e, Domain::M, Stage::Followup)?;
    let runtime_before = actual::primary(e, Domain::R, Stage::Before)?;
    let runtime_settled = actual::primary(e, Domain::R, Stage::Settled)?;
    let runtime_after = actual::primary(e, Domain::R, Stage::Followup)?;
    let original = actual::tuple(before, "turn_identity")?;
    let [command, turn, session] = original.as_slice() else {
        return Err(Rejection::Contradicted("original_turn_identity"));
    };
    require(
        turn.as_str() == target
            && *turn == &subject.resource_ref
            && *command != cancellation
            && actual::ids(before, "command_ids")?.contains(command)
            && actual::ids(runtime_before, "session_ids")?.contains(session),
        "original_turn_identity",
    )?;
    actual::runner_event(e, "interrupt_dispatch", cancellation)?;
    actual::event_matches(e, "turn_interrupted", terminal, "cancelled_turn_identity")?;
    actual::event_matches(e, "agent_ready", terminal, "agent_state")?;
    require(
        actual::tuple(terminal, "cancelled_turn_identity")?
            == [*command, *turn, *session, cancellation]
            && actual::id(terminal, "agent_state")?.as_str() == "ready"
            && actual::number(terminal, "interrupted_event_count")? == 1
            && actual::number(terminal, "log_seq_head")? > 0,
        "cancelled_turn_identity",
    )?;
    require(
        actual::number(after, "post_cutoff_tokens")? == 0
            && actual::tuple(after, "old_turn_cutoff_identity")? == [*turn, cancellation]
            && actual::number(after, "cutoff_log_seq")?
                == actual::number(terminal, "log_seq_head")?,
        "old_turn_output_cutoff",
    )?;
    require(
        actual::number(runtime_settled, "tool_pid_count")? == 0
            && actual::number(runtime_after, "tool_pid_count")? == 0,
        "settled_tool_processes",
    )?;
    let next = actual::tuple(after, "next_turn_identity")?;
    let [next_command, next_turn, next_session] = next.as_slice() else {
        return Err(Rejection::Contradicted("next_turn_identity"));
    };
    require(
        next_command != command
            && next_turn != turn
            && next_session == session
            && actual::ids(after, "command_ids")?.contains(next_command)
            && actual::ids(runtime_after, "session_ids")?.contains(next_session)
            && actual::id(after, "next_turn_state")?.as_str() == "completed",
        "next_turn_identity",
    )?;
    actual::event_matches(e, "next_turn_completed", after, "next_turn_identity")?;
    let next_after_interrupt = sample_latency(
        &e.event("turn_interrupted")?.at,
        &e.event("next_turn_completed")?.at,
        e.clocks,
    )
    .map_err(|_| Rejection::Contradicted("next_turn_order"))?;
    verdict(next_after_interrupt.strictly_ordered(), "next_turn_order")?;
    if variant == "turn_mid_tool_interrupt" {
        e.flag_is("tool_active_before", true)?;
        require(
            actual::number(runtime_before, "tool_pid_count")? > 0
                && actual::id(runtime_before, "active_tool_turn_ref")? == *turn,
            "tool_active_for_original_turn",
        )?;
        latency_check(
            e,
            "interrupt",
            Mark::InterruptDispatch,
            Mark::TurnInterruptedAndReady,
            Some(1_500),
        )?;
    }
    Ok(())
}

fn retained_context(e: &Evidence<'_>) -> Check {
    let before = observe(
        e.record(SubjectRole::Primary, Domain::R, Stage::Before),
        "runtime_before",
    )?;
    let after = observe(
        e.record(SubjectRole::Primary, Domain::R, Stage::Settled),
        "runtime_settled",
    )?;
    verdict(
        reconcile::retained(before, after, &["home_ref", "conversation_sha256"]),
        "retained_context",
    )
}

fn stopped(e: &Evidence<'_>, variant: &str) -> Check {
    e.state_is("agent_state_after", "stopped")?;
    e.count_is("post_stop_pid_count", 0)?;
    e.count_is("unfinished_after_stop", 0)?;
    require(
        observe(
            e.count("writer_size_before_followup"),
            "writer_size_before_followup",
        )? == observe(
            e.count("writer_size_after_followup"),
            "writer_size_after_followup",
        )?,
        "writer_stays_quiescent",
    )?;
    physical_before_terminal(e)?;
    retained_context(e)?;
    let subject = e.subject(SubjectRole::Primary)?;
    let stop = observe(subject.operation_ref.as_ref(), "stop_operation")?;
    let before = actual::primary(e, Domain::M, Stage::Before)?;
    let terminal = actual::primary(e, Domain::M, Stage::Terminal)?;
    let settled = actual::primary(e, Domain::M, Stage::Settled)?;
    let unfinished = actual::ids(before, "unfinished_command_ids")?;
    let stopped_commands = actual::ids(terminal, "interrupted_command_ids")?;
    require(
        actual::id(terminal, "agent_state")?.as_str() == "stopped"
            && actual::tuple(terminal, "stop_identity")? == [&subject.resource_ref, stop]
            && actual::ids(terminal, "unfinished_command_ids")?.is_empty()
            && actual::ids(settled, "unfinished_command_ids")?.is_empty()
            && unfinished == stopped_commands
            && unfinished.is_subset(&actual::ids(terminal, "command_ids")?),
        "atomic_command_settlement",
    )?;
    for key in [
        "stop_identity",
        "agent_state",
        "interrupted_command_ids",
        "unfinished_command_ids",
    ] {
        actual::event_matches(e, "terminal", terminal, key)?;
    }
    let baseline = actual::primary(e, Domain::R, Stage::Before)?;
    let physical = actual::primary(e, Domain::R, Stage::Terminal)?;
    let runtime_settled = actual::primary(e, Domain::R, Stage::Settled)?;
    let followup = actual::primary(e, Domain::R, Stage::Followup)?;
    require(
        actual::tuple(physical, "stop_process_scope")? == [&subject.resource_ref, stop],
        "stop_process_scope",
    )?;
    actual::event_matches(e, "physical_quiescence", physical, "stop_process_scope")?;
    let first_prompt = variant.starts_with("stop_first_");
    if !first_prompt {
        require(
            actual::number(runtime_settled, "live_pid_count")? == 0,
            "runtime_process_zero_after_stop",
        )?;
    }
    for record in [physical, followup] {
        require(
            actual::number(record, "live_pid_count")? == 0,
            "runtime_process_zero_after_stop",
        )?;
        require(
            actual::id(baseline, "home_ref")? == actual::id(record, "home_ref")?,
            "retained_agent_home",
        )?;
    }
    if variant == "stop_background_activity" {
        require(
            actual::number(baseline, "live_pid_count")? > 0,
            "background_process_observed",
        )?;
    }
    let size = actual::number(physical, "marker_size_bytes")?;
    let marker = actual::id(physical, "marker_sha256")?;
    require(
        Sha::new(marker.as_str()).is_ok()
            && size == actual::number(followup, "marker_size_bytes")?
            && Some(size) == e.count("writer_size_before_followup")
            && Some(size) == e.count("writer_size_after_followup")
            && marker == actual::id(followup, "marker_sha256")?,
        "writer_stays_quiescent",
    )?;
    if first_prompt {
        let first = actual::id(before, "first_command_ref")?;
        require(
            stopped_commands.contains(first),
            "first_command_interrupted",
        )?;
        actual::runner_event(e, "first_prompt_admitted", first)?;
        actual::runner_event(e, "stop_dispatch", stop)?;
        let restart = actual::tuple(settled, "restart_receipt")?;
        let [agent, restart_op] = restart.as_slice() else {
            return Err(Rejection::Contradicted("restart_receipt"));
        };
        require(
            *agent == &subject.resource_ref && *restart_op != stop,
            "restart_receipt",
        )?;
        actual::event_matches(e, "restart_ready", settled, "restart_receipt")?;
        let restart_after_followup = sample_latency(
            &followup.witness.at,
            &e.event("restart_ready")?.at,
            e.clocks,
        )
        .map_err(|_| Rejection::Contradicted("restart_after_stop_followup"))?;
        verdict(
            restart_after_followup.strictly_ordered(),
            "restart_after_stop_followup",
        )?;
        let attempt = observe(
            e.result.sample.attempts.iter().find(|attempt| {
                attempt.subject_ref == subject.subject_ref
                    && attempt.witness.artifact.locator.as_ref() == Some(restart_op)
            }),
            "restart_http_attempt",
        )?;
        require(
            attempt.witness.source == Source::Runner
                && matches!(attempt.http_status, Some(200..=299))
                && !e
                    .result
                    .sample
                    .attempts
                    .iter()
                    .any(|attempt| attempt.http_status == Some(409)),
            "restart_http_409_count",
        )?;
        e.count_is("restart_http_409_count", 0)?;
        let context = actual::id(baseline, "conversation_sha256")?;
        require(
            Sha::new(context.as_str()).is_ok()
                && Some(context.as_str()) == e.id("context_sha256_before")
                && Some(context.as_str()) == e.id("context_sha256_after"),
            "restart_preserves_context",
        )?;
        authority_state(e, "agent_state", "ready")
    } else {
        authority_state(e, "agent_state", "stopped")
    }
}

fn gateway(e: &Evidence<'_>) -> Check {
    e.count_is("gateway_503_count", 0)?;
    e.flag_is("old_binding_active", false)?;
    let subject = e.subject(SubjectRole::Primary)?;
    let deletion = observe(subject.operation_ref.as_ref(), "bound_agent_deletion")?;
    actual::runner_event(e, "dispatch", deletion)?;
    require(
        e.interval("unbind", "dispatch", "gateway_finality")? <= 5_000_000_000,
        "gateway_unbind_cap",
    )?;
    let before = observe(
        e.record(SubjectRole::Primary, Domain::G, Stage::Before),
        "gateway_before",
    )?;
    let after = observe(
        e.record(SubjectRole::Primary, Domain::G, Stage::Settled),
        "gateway_settled",
    )?;
    verdict(
        reconcile::retained(before, after, &["connection_ids"]),
        "gateway_shared_connections",
    )?;
    let activity = observe(before.facts.get("activity_ids"), "gateway_activity_ids")?;
    require(
        matches!(&activity.value, FactValue::Array(ids) if !ids.is_empty()),
        "actual_signed_ingress",
    )?;
    let unbound = observe(e.boolean("unbind_completed"), "unbind_completed")?;
    let routed = observe(e.boolean("permitted_new_route"), "permitted_new_route")?;
    require(unbound || routed, "gateway_terminal_route")?;
    let active_before = ids(before, "active_binding_ids")?;
    let active_after = ids(after, "active_binding_ids")?;
    let ingress = e.event("signed_ingress_observed")?;
    require(
        ingress.witness.source == Source::CmaegAudit,
        "signed_ingress_source",
    )?;
    let target = observe(
        ingress.witness.artifact.locator.as_ref(),
        "gateway_binding_identity",
    )?;
    require(
        before.included_refs.contains(target),
        "gateway_binding_scope",
    )?;
    let followup = actual::primary(e, Domain::G, Stage::Followup)?;
    let ingress_scope = actual::tuple(before, "signed_ingress_scope")?;
    let [binding, consumer, activity] = ingress_scope.as_slice() else {
        return Err(Rejection::Contradicted("signed_ingress_scope"));
    };
    require(
        *binding == target
            && actual::ids(before, "consumer_ids")?.contains(consumer)
            && actual::ids(before, "activity_ids")?.contains(activity),
        "signed_ingress_scope",
    )?;
    actual::event_matches(e, "signed_ingress_observed", before, "signed_ingress_scope")?;
    let binding_finality = actual::tuple(after, "binding_finality")?;
    require(
        binding_finality == [target, deletion],
        "gateway_finality_scope",
    )?;
    actual::event_matches(e, "gateway_finality", after, "binding_finality")?;
    require(
        actual::number(after, "http_503_count")? == 0
            && actual::number(followup, "http_503_count")? == 0,
        "gateway_503_count",
    )?;
    let prior_consumers = actual::ids(before, "consumer_ids")?;
    let remaining_consumers = actual::ids(followup, "consumer_ids")?;
    require(
        !actual::ids(followup, "active_binding_ids")?.contains(target)
            && actual::ids(after, "active_binding_ids")?
                == actual::ids(followup, "active_binding_ids")?
            && actual::ids(before, "connection_ids")? == actual::ids(followup, "connection_ids")?
            && prior_consumers
                .difference(&remaining_consumers)
                .all(|id| id == consumer),
        "gateway_followup_scope",
    )?;
    let target = FactItem::Id(target.clone());
    require(
        active_before.contains(&target)
            && !active_after.contains(&target)
            && active_before
                .iter()
                .all(|binding| binding == &target || active_after.contains(binding)),
        "only_target_binding_changed",
    )?;
    if routed {
        let permitted = ids(after, "permitted_new_target_ids")?;
        let replacement = e.event("permitted_route_observed")?;
        require(
            replacement.witness.source == Source::CmaegAudit,
            "permitted_route_source",
        )?;
        let target = observe(
            replacement.witness.artifact.locator.as_ref(),
            "permitted_target_identity",
        )?;
        let target = FactItem::Id(target.clone());
        require(permitted.contains(&target), "permitted_gateway_replacement")?;
        gateway_binding_additions(active_before, active_after, Some(&target))
    } else {
        gateway_binding_additions(active_before, active_after, None)
    }
}

pub(super) fn gateway_binding_additions(
    before: &[FactItem],
    after: &[FactItem],
    permitted_replacement: Option<&FactItem>,
) -> Check {
    let additions = after.iter().filter(|binding| !before.contains(binding));
    require(
        additions.eq(permitted_replacement),
        "unexpected_gateway_binding",
    )
}

fn ids<'a>(record: &'a Reconcile, key: &'static str) -> Result<&'a [FactItem], Rejection> {
    match observe(record.facts.get(key), key)?.value {
        FactValue::Array(ref items) if items.iter().all(|item| matches!(item, FactItem::Id(_))) => {
            Ok(items)
        }
        _ => Err(Rejection::Contradicted(key)),
    }
}

fn physical_before_terminal(e: &Evidence<'_>) -> Check {
    let observed = e.event("physical_quiescence")?;
    let terminal = e.event("terminal")?;
    require(
        matches!(
            observed.witness.source,
            Source::Runtime | Source::K8sOperator
        ) && terminal.witness.source == Source::MongoMajority,
        "physical_terminal_sources",
    )?;
    let ordered = sample_latency(&observed.at, &terminal.at, e.clocks)
        .map_err(|_| Rejection::Contradicted("physical_before_terminal"))?;
    verdict(ordered.strictly_ordered(), "physical_before_terminal")
}

fn rollback_order(e: &Evidence<'_>) -> Check {
    verdict(
        reconcile::rollback_order(
            e.event("rollback_entered")?,
            e.event("physical_quiescence")?,
            e.event("rollback_commit")?,
            e.clocks,
        ),
        "rollback_order",
    )
}

fn replay(e: &Evidence<'_>) -> Check {
    for key in [
        "same_logical_identity",
        "original_deadline_preserved",
        "terminal_receipt_identical",
    ] {
        e.flag_is(key, true)?;
    }
    for key in [
        "duplicate_effect_count",
        "receipt_state_regressions",
        "unauthorized_state_mutation_count",
    ] {
        e.count_is(key, 0)?;
    }
    let attempts = &e.result.sample.attempts;
    let first = observe(attempts.first(), "initial_attempt")?;
    let receipt = observe(first.request_sha256.as_ref(), "original_request_sha256")?;
    let repeated = attempts
        .iter()
        .filter(|attempt| attempt.request_sha256.as_ref() == Some(receipt));
    require(repeated.count() >= 2, "same_fingerprint_replay")
}
