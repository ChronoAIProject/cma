use cma_operation_runner::fenced_timeout::remove_workspace_claimed_memory::*;
use cma_operation_runner::fenced_timeout::workspace_removal_terminal::MemoryRemovalRoster;
use cma_operation_runner::removal::RemovalChildScope;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn evidence_mode_preserves_roster_refusals() {
    use MemoryRemovalRoster::{Conflict, Corrupt, Matched};
    use RemovalEvidenceMode::{ConfirmTerminal, ValidateDeleted};

    let damaged = removal_evidence_read(Corrupt, ConfirmTerminal);
    let moved = removal_evidence_read(Conflict, ValidateDeleted);
    let deleted = removal_evidence_read(Matched, ValidateDeleted);
    let all = removal_evidence_read(Matched, ConfirmTerminal);
    let ghost exact = damaged is Corrupt && moved is Drift && deleted is DeletedAgents && all is AllVictims;
    assert(exact); // checks removal_evidence_read_result as removal_evidence_read_result with remove_workspace_claimed_memory_client::evidence_mode_preserves_roster_refusals in remove_workspace_claimed_memory::evidence_mode_preserves_roster_refusals
}

pub fn terminal_answer_requires_completed_evidence() {
    let accepted = removal_terminal_answer::<u64>(Ok(true));
    let absent = removal_terminal_answer::<u64>(Ok(false));
    let failed = removal_terminal_answer(Err(31u64));
    assert(accepted && !absent && !failed); // checks removal_terminal_answer_result as removal_terminal_answer_result with remove_workspace_claimed_memory_client::terminal_answer_requires_completed_evidence in remove_workspace_claimed_memory::terminal_answer_requires_completed_evidence
}

pub fn roster_member_requires_the_original_workspace(workspace: &str, observed: &str) {
    let exact = removal_roster_member(workspace, workspace);
    let compared = removal_roster_member(workspace, observed);
    let ghost correct = exact && (compared <==> workspace@ == observed@);
    assert(correct); // checks removal_roster_member_result as removal_roster_member_result with remove_workspace_claimed_memory_client::roster_member_requires_the_original_workspace in remove_workspace_claimed_memory::roster_member_requires_the_original_workspace
}

pub fn active_child_action_checks_scope_before_status(owner: &str, other: &str) {
    let workspace = RemovalChildScope { workspace_id: "workspace", sandbox_id: "sandbox", owner };
    let foreign = RemovalChildScope { workspace_id: "workspace", sandbox_id: "sandbox", owner: other };
    let starting = active_removal_child_action(workspace, workspace, AgentStatus::Starting);
    let paused = active_removal_child_action(workspace, workspace, AgentStatus::Paused);
    let stopped = active_removal_child_action(workspace, workspace, AgentStatus::Stopped);
    let deleting = active_removal_child_action(workspace, workspace, AgentStatus::Deleting);
    let attempted = active_removal_child_action(workspace, foreign, AgentStatus::Failed);
    let ghost exact = starting is Stop && paused is Stop && stopped is Delete
        && deleting is Skip && (attempted is Delete <==> owner@ == other@)
        && (attempted is Conflict <==> owner@ != other@);
    assert(exact); // checks active_removal_child_result as active_removal_child_result with remove_workspace_claimed_memory_client::active_child_action_checks_scope_before_status in remove_workspace_claimed_memory::active_child_action_checks_scope_before_status
}

}
