use super::{
    assessment::{latency_check, verdict, Evidence},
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
        let key = match case.row_id {
            Row::Row812 => "recreate_gap",
            Row::Row813 => "starting_overlap",
            _ => "stop_gap",
        };
        let observed = e.ns(key)?;
        require(
            observed.abs_diff(u128::from(offset) * 1_000_000)
                <= case.scenario_offset_tolerance_ns.get(),
            key,
        )?;
    }
    match variant {
        "workspace_create_empty" | "workspace_create_small_repo" => {
            e.state_is("final_state", "ready")?;
            authority_state(e, "workspace_state", "ready")
        }
        "workspace_setup_failure" => {
            let Some(FactValue::Int(code)) = e.fact("setup_exit_code") else {
                return Err(Rejection::Missing("setup_exit_code"));
            };
            require(code.get() != 0, "setup_exit_code")?;
            e.flag_is("failed_final_path_present", false)?;
            e.state_is("final_state", "failed")?;
            authority_state(e, "workspace_state", "failed")
        }
        "workspace_delete_active" => {
            workspace_removed(e)?;
            physical_before_terminal(e)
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
            authority_state(e, "agent_state", "ready")
        }
        "agent_start_failure"
        | "agent_start_timeout"
        | "starting_delete"
        | "starting_parent_retire" => startup_rollback(e, variant),
        "turn_admit" => {
            e.count_is("command_effect_count", 1)?;
            e.event("durable_admitted").map(|_| ())
        }
        "turn_interrupt" | "turn_mid_tool_interrupt" => turn_interrupt(e, variant),
        "turn_revive_timeout" => {
            e.state_is("revive_timeout_command_state", "failed")?;
            authority_state(e, "sandbox_state", "paused")?;
            authority_state(e, "command_state", "failed")?;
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
                tombstone(e)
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
    authority_state(e, "workspace_state", "removed")
}

fn tombstone(e: &Evidence<'_>) -> Check {
    let record = observe(
        e.record(SubjectRole::Primary, Domain::M, Stage::Terminal),
        "lineage_tombstone_at_terminal",
    )?;
    let terminal = observe(record.facts.get("tombstone_ids"), "tombstone_ids")?;
    let retained = observe(
        e.record(SubjectRole::Primary, Domain::M, Stage::Settled),
        "lineage_tombstone_settlement",
    )?;
    let consumed = observe(retained.facts.get("tombstone_ids"), "tombstone_ids")?;
    require(
        matches!((&terminal.value, &consumed.value), (FactValue::Array(before), FactValue::Array(after))
            if !before.is_empty() && before.iter().all(|item| !after.contains(item))),
        "lineage_tombstone_consumed",
    )
}

fn offline_workspace(e: &Evidence<'_>) -> Check {
    e.count_is("offline_runtime_rpc_count", 0)?;
    e.count_is("offline_revive_count", 0)?;
    e.flag_is("old_directory_present_after_revive", false)?;
    tombstone(e)
}

fn workspace_namesake(e: &Evidence<'_>) -> Check {
    let old = observe(e.id("old_workspace_ref"), "old_workspace_ref")?;
    let new = observe(e.id("new_workspace_ref"), "new_workspace_ref")?;
    let subjects = &e.result.sample.subjects;
    require(
        old != new
            && subjects
                .iter()
                .any(|s| s.role == SubjectRole::Primary && s.resource_ref.as_str() == old)
            && subjects
                .iter()
                .any(|s| s.role == SubjectRole::Replacement && s.resource_ref.as_str() == new),
        "distinct_workspace_lineage",
    )?;
    e.flag_is("new_directory_present_after_sweep", true)?;
    require(e.ns("recreate_gap")? < 100_000_000, "recreate_gap")?;
    let before = observe(
        e.record(SubjectRole::Replacement, Domain::R, Stage::Before),
        "replacement_before",
    )?;
    let after = observe(
        e.record(SubjectRole::Replacement, Domain::R, Stage::Settled),
        "replacement_after",
    )?;
    verdict(
        reconcile::retained(before, after, &["marker_sha256"]),
        "replacement_marker_preserved",
    )?;
    require(
        observe(e.id("new_marker_sha256_before"), "new_marker_sha256_before")?
            == observe(e.id("new_marker_sha256_after"), "new_marker_sha256_after")?,
        "replacement_marker_preserved",
    )
}

fn startup_rollback(e: &Evidence<'_>, variant: &str) -> Check {
    let preempted = matches!(variant, "starting_delete" | "starting_parent_retire");
    e.flag_is("original_starting_observed", true)?;
    e.count_is("residual_worktree_count", 0)?;
    e.count_is("residual_slot_pid_count", 0)?;
    e.count_is("stuck_operation_count", 0)?;
    let (state, command) = if preempted {
        ("deleted", "interrupted")
    } else {
        ("failed", "failed")
    };
    e.state_is("final_state", state)?;
    e.state_is("first_command_state", command)?;
    authority_state(e, "agent_state", state)?;
    authority_state(e, "command_state", command)?;
    if preempted {
        require(
            e.ns("delete_to_deleted")? <= 3_000_000_000,
            "delete_to_deleted",
        )?;
        physical_before_terminal(e)
    } else {
        require(e.ns("e2e")? <= 60_000_000_000, "agent_start_cap")?;
        rollback_order(e)
    }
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
    e.event("next_turn_completed")?;
    if variant == "turn_mid_tool_interrupt" {
        e.flag_is("tool_active_before", true)?;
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
    let before = observe(
        e.record(SubjectRole::Primary, Domain::M, Stage::Before),
        "command_inventory_before_stop",
    )?;
    let terminal = observe(
        e.record(SubjectRole::Primary, Domain::M, Stage::Terminal),
        "command_inventory_at_stop",
    )?;
    let unfinished = ids(before, "unfinished_command_ids")?;
    require(
        ids(terminal, "unfinished_command_ids")?.is_empty(),
        "unfinished_at_stop",
    )?;
    let commands = ids(terminal, "command_ids")?;
    require(
        unfinished.iter().all(|command| commands.contains(command)),
        "stop_preserves_command_history",
    )?;
    let physical = observe(
        e.record(SubjectRole::Primary, Domain::R, Stage::Terminal),
        "runtime_at_stop",
    )?;
    require(
        matches!(physical.facts.get("live_pid_count").map(|fact| &fact.value), Some(FactValue::Int(count)) if count.get() == 0),
        "runtime_process_zero_at_stop",
    )?;
    if variant.starts_with("stop_first_") {
        e.count_is("restart_http_409_count", 0)?;
        require(
            observe(e.id("context_sha256_before"), "context_sha256_before")?
                == observe(e.id("context_sha256_after"), "context_sha256_after")?,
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
    require(e.ns("unbind")? <= 5_000_000_000, "gateway_unbind_cap")?;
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
