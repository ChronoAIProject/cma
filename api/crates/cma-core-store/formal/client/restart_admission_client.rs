use cma_core_store::{agent_control_transaction::restart_admission::rules::*, agent_log_segments::writer_plan::capacity::AppendCapacity};
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};
use vstd::prelude::*;

verus! {

fn only_the_owner_with_an_own_claim_restarts(id: &str, other: &str)
    requires id@ != other@,
{
    let asks = AskedRestart { owner: id, caller: id, claimed_by: id, operation: id, expected: id };
    let allowed = restart_allowed(&asks, true, true);
    let refused = restart_allowed(&asks, false, true);
    let unkeyed = restart_allowed(&asks, true, false);
    let foreign = restart_allowed(&AskedRestart { owner: other, ..asks }, true, true);
    let borrowed = restart_allowed(&AskedRestart { claimed_by: other, ..asks }, true, true);
    let another = restart_allowed(&AskedRestart { operation: other, ..asks }, true, true);
    assert(allowed && !refused && !unkeyed && !foreign && !borrowed && !another); // checks restart_caller_rule with restart_admission_client::only_the_owner_with_an_own_claim_restarts in restart_admission::only_the_owner_with_an_own_claim_restarts
}

fn an_acceptance_answers_only_for_its_agent(id: &str, other: &str)
    requires id@ != other@, id@ != ""@,
{
    proof { reveal_strlit(""); }
    let stored = RepeatedRestart { agent: id, revision: 7, timed: true, incarnation: 2, stop: id };
    let same = acceptance_answers(&stored, id, 7);
    let later = acceptance_answers(&stored, id, 9);
    let early = acceptance_answers(&stored, id, 6);
    let foreign = acceptance_answers(&stored, other, 7);
    let unset = acceptance_answers(&RepeatedRestart { revision: 0, ..stored }, id, 7);
    let untimed = acceptance_answers(&RepeatedRestart { timed: false, ..stored }, id, 7);
    let first = acceptance_answers(&RepeatedRestart { incarnation: 1, ..stored }, id, 7);
    let unnamed = acceptance_answers(&RepeatedRestart { stop: "", ..stored }, id, 7);
    assert(same && later && !early && !foreign && !unset && !untimed && !first && !unnamed); // checks restart_repeated_rule with restart_admission_client::an_acceptance_answers_only_for_its_agent in restart_admission::a_repeated_request_answers_only_for_its_own_agent
}

fn a_restart_names_one_stop(id: &str, other: &str)
    requires id@ != other@,
{
    let stop = NamedStop { agent: id, workspace: id, sandbox: id, operation: id };
    let same = stop_named(&stop, 3, &stop);
    let unfenced = stop_named(&stop, 0, &stop);
    let foreign = stop_named(&NamedStop { agent: other, ..stop }, 3, &stop);
    let moved = stop_named(&NamedStop { workspace: other, ..stop }, 3, &stop);
    let rehomed = stop_named(&NamedStop { sandbox: other, ..stop }, 3, &stop);
    let another = stop_named(&NamedStop { operation: other, ..stop }, 3, &stop);
    assert(same && !unfenced && !foreign && !moved && !rehomed && !another); // checks restart_stop_rule with restart_admission_client::a_restart_names_one_stop in restart_admission::a_repeated_request_names_its_own_stop
}

fn a_scheduled_restart_keeps_its_work(lease: &u64) {
    let yes = |lease: &u64| -> (held: bool) ensures held { true };
    let no = |lease: &u64| -> (held: bool) ensures !held { false };
    let unasked = |lease: &u64| -> (held: bool) requires false { true };
    let kept = schedule_kept(7, 7, true, Some(lease), yes);
    let unqualified = schedule_kept(7, 7, true, Some(lease), no);
    let replaced = schedule_kept(7, 7, false, Some(lease), yes);
    let unleased = schedule_kept(7, 7, true, None, unasked);
    let moved_on = schedule_kept(7, 8, false, Some(lease), no);
    assert(kept && !unqualified && !replaced && !unleased && moved_on); // checks restart_schedule_rule with restart_admission_client::a_scheduled_restart_keeps_its_work in restart_admission::a_repeated_request_answers_only_for_its_own_schedule
}

fn only_a_later_runtime_is_repaired() {
    let later = later_source(Some(4u64), true);
    let same = later_source(Some(4u64), false);
    let none = later_source(None::<u64>, true);
    assert(later == Some(4u64) && same is None && none is None); // checks restart_later_rule with restart_admission_client::only_a_later_runtime_is_repaired in restart_admission::only_a_later_runtime_is_repaired
}

fn a_later_runtime_needs_its_record() {
    let unneeded = runtime_record(false, true);
    let repaired = runtime_record(true, true);
    let old = runtime_record(true, false);
    assert(unneeded is Unneeded && repaired is Stored && old is Expected); // checks restart_record_rule with restart_admission_client::a_later_runtime_needs_its_record in restart_admission::an_admission_stores_or_requires_the_record_of_a_later_runtime
}

fn each_operation_has_its_own_proof() {
    let stopped = proof_of(MajorOpKind::StopAgent, 1u64, 2u64);
    let cancelled = proof_of(MajorOpKind::RestartAgent, 1u64, 2u64);
    let started = proof_of(MajorOpKind::StartAgent, 1u64, 2u64);
    let deleted = proof_of(MajorOpKind::DeleteAgent, 1u64, 2u64);
    assert(stopped == Some(1u64) && cancelled == Some(2u64) && started is None && deleted is None); // checks restart_proof_rule with restart_admission_client::each_operation_has_its_own_proof in restart_admission::an_admission_names_the_proof_of_the_ended_operation
}

fn the_command_order_never_falls() {
    let first = order_kept(Some(3), None);
    let empty = order_kept(None, None);
    let same = order_kept(Some(3), Some(3));
    let later = order_kept(Some(4), Some(3));
    let lower = order_kept(Some(2), Some(3));
    let lost = order_kept(None, Some(0));
    assert(first && empty && same && later && !lower && !lost); // checks restart_order_rule with restart_admission_client::the_command_order_never_falls in restart_admission::the_command_order_never_falls
}

fn a_full_workspace_names_its_agents() {
    let room = workspace_full(4, 5);
    let full = workspace_full(5, 5);
    let many = workspace_full(300, 5);
    let closed = workspace_full(0, 0);
    assert(room is None && full == Some(5u8) && many == Some(255u8) && closed == Some(0u8)); // checks restart_limit_rule with restart_admission_client::a_full_workspace_names_its_agents in restart_admission::a_full_workspace_names_its_agents
}

fn only_a_restarting_agent_wakes_its_sandbox() {
    let restarting = woken_sandbox(AgentStatus::Restarting, 6u64);
    let working = woken_sandbox(AgentStatus::Working, 6u64);
    let stopped = woken_sandbox(AgentStatus::Stopped, 6u64);
    assert(restarting == Some(6u64) && working is None && stopped is None); // checks restart_wake_rule with restart_admission_client::only_a_restarting_agent_wakes_its_sandbox in restart_admission::only_a_restarting_agent_wakes_its_sandbox
}

fn only_entries_use_the_room_of_a_stop() {
    let plain = restart_capacity(0);
    let one = restart_capacity(1);
    assert(plain is Normal && one is StopOrFailure); // checks restart_capacity_rule with restart_admission_client::only_entries_use_the_room_of_a_stop in restart_admission::only_entries_use_the_room_of_a_stop
}

}
