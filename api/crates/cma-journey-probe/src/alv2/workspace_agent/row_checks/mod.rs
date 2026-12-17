use super::{
    assessment::{latency_check, verdict, Evidence},
    authority as actual,
    catalog::Mark,
    predicates::{observe, require, Check, Rejection},
};
use crate::alv2::{evidence::sample_latency, reconcile, types::*};

mod agent;
mod common;
mod gateway;
mod startup;
mod turn;
mod workspace;

use agent::*;
use common::*;
use gateway::gateway;
#[cfg(test)]
pub(super) use gateway::gateway_binding_additions;
use startup::*;
use turn::*;
use workspace::*;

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
            stopped(e, case)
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
