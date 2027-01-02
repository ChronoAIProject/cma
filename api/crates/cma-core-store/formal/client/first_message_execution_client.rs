use cma_core_store::trigger_first_messages::execution::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::{resource_access::ResourceOwner, SubjectId};
use vstd::prelude::*;

verus! {

fn each_mark_of_a_cleanup_holds_the_row() {
    let free = is_held_by_cleanup(false, false);
    let admitted = is_held_by_cleanup(true, false);
    let running = is_held_by_cleanup(false, true);
    assert(!free && admitted && running); // checks execution_cleanup_rule with first_message_execution_client::each_mark_of_a_cleanup_holds_the_row in trigger_first_message_execution::a_cleanup_stops_every_execution
}

fn a_stopping_agent_runs_nothing() {
    let live = agent_executes(true, false);
    let stopping = agent_executes(true, true);
    let ended = agent_executes(false, false);
    assert(live && !stopping && !ended); // checks execution_agent_rule with first_message_execution_client::a_stopping_agent_runs_nothing in trigger_first_message_execution::only_a_live_agent_executes
}

fn an_expired_or_foreign_claim_runs_nothing() {
    let own = ClaimProof { same_claim: true, has_ended: false, lease_lives: Some(true) };
    let runs = claim_is_current(own);
    let expired = claim_is_current(ClaimProof { lease_lives: Some(false), ..own });
    let foreign = claim_is_current(ClaimProof { same_claim: false, ..own });
    let ended = claim_is_current(ClaimProof { has_ended: true, ..own });
    let unclaimed = claim_is_current(ClaimProof { lease_lives: None, ..own });
    assert(runs && !expired && !foreign && !ended && unclaimed); // checks execution_claim_rule with first_message_execution_client::an_expired_or_foreign_claim_runs_nothing in trigger_first_message_execution::a_caller_runs_only_under_its_own_claim
}

fn a_changed_or_late_command_is_not_ready() {
    let waiting = command_is_ready(true, true, false);
    let changed = command_is_ready(false, true, false);
    let claimed = command_is_ready(true, false, false);
    let late = command_is_ready(true, true, true);
    assert(waiting && !changed && !claimed && !late); // checks execution_ready_rule with first_message_execution_client::a_changed_or_late_command_is_not_ready in trigger_first_message_execution::only_a_waiting_command_with_a_free_lane_is_ready
}

fn an_expired_claim_never_gets_its_fence_again(order: u64, fence: u64)
    requires 0 < order < u64::MAX, fence < u64::MAX,
{
    let next = LaneProof { is_leased: false, order, last_order: order, expired_fence: Some(fence), next_fence: fence + 1 };
    let free = lane_is_free(next);
    let first = lane_is_free(LaneProof { expired_fence: None, next_fence: 1, ..next });
    let reused = lane_is_free(LaneProof { next_fence: fence, ..next });
    let leased = lane_is_free(LaneProof { is_leased: true, ..next });
    let unknown = lane_is_free(LaneProof { last_order: order - 1, ..next });
    assert(free && first && !reused && !leased && !unknown); // checks execution_lane_rule with first_message_execution_client::an_expired_claim_never_gets_its_fence_again in trigger_first_message_execution::only_a_waiting_command_with_a_free_lane_is_ready
}

fn a_retiring_sandbox_runs_nothing() {
    let active = parent_executes(SandboxStatus::Active);
    let paused = parent_executes(SandboxStatus::Paused);
    let failed = parent_executes(SandboxStatus::Failed);
    let retiring = parent_executes(SandboxStatus::Retiring);
    let retired = parent_executes(SandboxStatus::Retired);
    assert(active && paused && !failed && !retiring && !retired); // checks execution_parent_rule with first_message_execution_client::a_retiring_sandbox_runs_nothing in trigger_first_message_execution::a_finished_sandbox_runs_no_command
}

fn a_broken_line_runs_nothing() {
    proof { reveal_strlit("sandbox"); reveal_strlit("workspace"); reveal_strlit("agent"); reveal_strlit("owner"); reveal_strlit("other"); }
    let line = LineageProof { sandbox: "sandbox", workspace: "workspace", agent: "agent", owner: "owner", workspace_sandbox: "sandbox", workspace_owner: "owner", workspace_is_ready: true, worktree_agent: Some("agent"), worktree_workspace: "workspace", worktree_sandbox: "sandbox", worktree_owner: "owner", worktree_is_ready: true };
    let ready = lineage_is_ready(line);
    let foreign_workspace = lineage_is_ready(LineageProof { workspace_owner: "other", ..line });
    let moved_workspace = lineage_is_ready(LineageProof { workspace_sandbox: "other", ..line });
    let preparing = lineage_is_ready(LineageProof { workspace_is_ready: false, ..line });
    let unassigned = lineage_is_ready(LineageProof { worktree_agent: None, ..line });
    let reassigned = lineage_is_ready(LineageProof { worktree_agent: Some("other"), ..line });
    let moved_worktree = lineage_is_ready(LineageProof { worktree_workspace: "other", ..line });
    let split = lineage_is_ready(LineageProof { worktree_sandbox: "other", ..line });
    let foreign_worktree = lineage_is_ready(LineageProof { worktree_owner: "other", ..line });
    let creating = lineage_is_ready(LineageProof { worktree_is_ready: false, ..line });
    assert(ready && !foreign_workspace && !moved_workspace && !preparing && !unassigned && !reassigned && !moved_worktree && !split && !foreign_worktree && !creating); // checks execution_lineage_rule with first_message_execution_client::a_broken_line_runs_nothing in trigger_first_message_execution::a_broken_line_to_the_agent_runs_nothing
}

fn an_attempt_counts_only_under_an_execution(before: u32)
    requires before < u32::MAX,
{
    let kept = attempt_is_fenced(Some((before, before)), false);
    let free = attempt_is_fenced(Some((before, (before + 1) as u32)), false);
    let fenced = attempt_is_fenced(Some((before, (before + 1) as u32)), true);
    let unbound = attempt_is_fenced(None, false);
    let strange = attempt_is_fenced(None, true);
    assert(kept && !free && fenced && unbound && !strange); // checks execution_attempt_rule with first_message_execution_client::an_attempt_counts_only_under_an_execution in trigger_first_message_execution::a_new_attempt_needs_an_execution
}

fn an_organization_is_not_its_person(one: SubjectId, same: SubjectId, two: SubjectId)
    requires one.0@ == same.0@, one.0@ != two.0@,
{
    let person = ResourceOwner::Person { subject: one };
    let organization = ResourceOwner::Organization { subject: same };
    let other = ResourceOwner::Person { subject: two };
    let own = owner_is_named(&person, &person);
    let whole = owner_is_named(&organization, &organization);
    let crossed = owner_is_named(&person, &organization);
    let back = owner_is_named(&organization, &person);
    let foreign = owner_is_named(&person, &other);
    assert(own && whole && !crossed && !back && !foreign); // checks execution_owner_rule with first_message_execution_client::an_organization_is_not_its_person in trigger_first_message_execution::a_sandbox_without_a_policy_belongs_to_its_person
}

} // verus!
