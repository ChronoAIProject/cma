use cma_operation_runner::fenced_timeout::remove_workspace_offline::*;
use cma_sandbox_domain::{
    first_message_shape::FirstMessageDelivery,
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::AgentStatus,
};
use vstd::prelude::*;

verus! {

pub fn directory_segment_refuses_dot_and_slash() {
    let dot = removal_directory_segment(".");
    let slash = removal_directory_segment("a/b");
    let accepted = removal_directory_segment("a");
    proof {
        reveal_strlit(".");
        reveal_strlit("..");
        reveal_strlit("a/b");
        reveal_strlit("a");
        assert(!removal_segment_character("a/b"@[1]));
        assert(forall |i: int| 0 <= i < "a"@.len() ==> removal_segment_character(#[trigger] "a"@[i]));
    }
    assert(!dot && !slash && accepted); // checks removal_directory_segment_result with remove_workspace_offline_client::directory_segment_refuses_dot_and_slash in remove_workspace_offline::directory_segment_keeps_only_one_safe_component
}

pub fn directory_root_refuses_invalid_name_and_foreign_path() {
    let accepted = removal_directory_root("/home/cma/", "project", true, "/home/cma/project");
    let name = removal_directory_root("/home/cma/", "project", false, "/home/cma/project");
    let path = removal_directory_root("/home/cma/", "project", true, "/home/cma/other");
    proof {
        reveal_strlit("/home/cma/");
        reveal_strlit("project");
        reveal_strlit("/home/cma/project");
        reveal_strlit("/home/cma/other");
        assert("/home/cma/project"@ =~= "/home/cma/"@ + "project"@);
        assert("/home/cma/other"@ != "/home/cma/"@ + "project"@);
    }
    assert(accepted && !name && !path); // checks removal_directory_root_result with remove_workspace_offline_client::directory_root_refuses_invalid_name_and_foreign_path in remove_workspace_offline::directory_root_binds_the_validated_name
}

pub fn worktree_path_requires_a_positive_ordinal_and_exact_text(root: &str, name: &str, path: &str) {
    let live = removal_directory_worktree(root, name, Some(1), path);
    let zero = removal_directory_worktree(root, name, Some(0), path);
    let absent = removal_directory_worktree(root, name, None, path);
    let ghost expected = (live <==> path@ == root@ + "/.worktrees/"@ + name@) && !zero && !absent;
    assert(expected); // checks removal_directory_worktree_result with remove_workspace_offline_client::worktree_path_requires_a_positive_ordinal_and_exact_text in remove_workspace_offline::worktree_path_binds_the_root_and_exact_name
}

pub fn home_identity_distinguishes_all_observations() {
    let ready = removal_home_identity::<u64, u64>(Some(Ok(73)));
    let missing = removal_home_identity::<u64, u64>(None);
    let corrupt = removal_home_identity::<u64, u64>(Some(Err(54)));
    assert(ready == Ok(73) && missing == Err(RemovalHomeError::NotReady) && corrupt == Err(RemovalHomeError::Corrupt(54))); // checks removal_home_identity_result with remove_workspace_offline_client::home_identity_distinguishes_all_observations in remove_workspace_offline::home_identity_preserves_missing_corrupt_and_exact
}

pub fn child_entry_distinguishes_selected_delete() {
    let existing = offline_removal_child_entry(AgentStatus::Deleting, None);
    let eligible = offline_removal_child_entry(AgentStatus::Stopped, Some(MajorOpKind::DeleteAgent));
    let closed = offline_removal_child_entry(AgentStatus::Stopped, Some(MajorOpKind::StopAgent));
    assert(existing && eligible && !closed); // checks offline_removal_child_entry_result with remove_workspace_offline_client::child_entry_distinguishes_selected_delete in remove_workspace_offline::child_entry_requires_the_existing_or_selected_delete
}

pub fn held_stop_reason_keeps_its_exact_payload() {
    let stop = LeaseObservation { id: "stop", kind: MajorOpKind::StopAgent, fence: 2, owner: "holder", until_ms: 10, deadline_ms: 45, phase: OpExecPhase::Executing, origin: 1 };
    let rollback = LeaseObservation { phase: OpExecPhase::FencingRollback, ..stop };
    let expected = offline_removal_stop_reason(AgentStatus::Stopping, Some(stop), Some(7u64));
    let worn = offline_removal_stop_reason(AgentStatus::Stopping, Some(rollback), Some(7u64));
    let other = offline_removal_stop_reason(AgentStatus::Stopped, None, Some(8u64));
    assert(expected == Ok(Some(7)) && worn is Err && other == Ok(None)); // checks offline_removal_stop_reason_result with remove_workspace_offline_client::held_stop_reason_keeps_its_exact_payload in remove_workspace_offline::stop_and_delete_require_executing_custody
}

pub fn pause_projection_contains_the_three_live_states() {
    let ready = offline_removal_child_pause(AgentStatus::Ready);
    let working = offline_removal_child_pause(AgentStatus::Working);
    let waiting = offline_removal_child_pause(AgentStatus::WaitingApproval);
    let stopping = offline_removal_child_pause(AgentStatus::Stopping);
    assert(ready && working && waiting && !stopping); // checks offline_removal_child_pause_result with remove_workspace_offline_client::pause_projection_contains_the_three_live_states in remove_workspace_offline::projection_pauses_only_the_live_states
}

pub fn delete_refuses_zero_fence_or_wrong_status() {
    let delete = LeaseObservation { id: "delete", kind: MajorOpKind::DeleteAgent, fence: 2, owner: "holder", until_ms: 10, deadline_ms: 45, phase: OpExecPhase::Executing, origin: 1 };
    let zero = LeaseObservation { fence: 0, ..delete };
    let accepted = offline_removal_delete_lease(AgentStatus::Deleting, Some(LeaseObservation { ..delete }));
    let absent = offline_removal_delete_lease(AgentStatus::Deleting, None);
    let invalid = offline_removal_delete_lease(AgentStatus::Deleting, Some(zero));
    let moved = offline_removal_delete_lease(AgentStatus::Deleted, Some(delete));
    assert(accepted && !absent && !invalid && !moved); // checks offline_removal_delete_lease_result with remove_workspace_offline_client::delete_refuses_zero_fence_or_wrong_status in remove_workspace_offline::stop_and_delete_require_executing_custody
}

pub fn history_tail_agrees_with_the_actual_sequence() {
    let absent_is_zero = offline_removal_history_tail(None, 0);
    let absent_is_not_positive = offline_removal_history_tail(None, 1);
    let exact = offline_removal_history_tail(Some(3), 3);
    let drift = offline_removal_history_tail(Some(3), 2);
    assert(absent_is_zero && !absent_is_not_positive && exact && !drift); // checks offline_removal_history_tail_result with remove_workspace_offline_client::history_tail_agrees_with_the_actual_sequence in remove_workspace_offline::history_tail_and_first_message_keep_their_exact_inputs
}

pub fn first_message_keeps_its_original_payload_and_failure_route() {
    let terminal = offline_removal_first_message(Some((9u64, FirstMessageDelivery::Completed)));
    let queued = offline_removal_first_message(Some((10u64, FirstMessageDelivery::Queued)));
    let attempted = offline_removal_first_message(Some((11u64, FirstMessageDelivery::DispatchFenced)));
    let ghost expected = terminal is Preserve
        && (queued matches OfflineRemovalFirstMessage::FailBeforeDispatch(value) && value == 10)
        && (attempted matches OfflineRemovalFirstMessage::FailAttempted(value) && value == 11);
    assert(expected); // checks offline_removal_first_message_result with remove_workspace_offline_client::first_message_keeps_its_original_payload_and_failure_route in remove_workspace_offline::history_tail_and_first_message_keep_their_exact_inputs
}

pub fn backlink_binds_both_distinct_coordinates(workspace: &str, agent: &str, observed: &str, named: &str) {
    let accepted = offline_removal_worktree_backlink(workspace, agent, workspace, Some(agent));
    let absent = offline_removal_worktree_backlink(workspace, agent, workspace, None);
    let actual = offline_removal_worktree_backlink(workspace, agent, observed, Some(named));
    let ghost expected = accepted && !absent && (actual <==> workspace@ == observed@ && agent@ == named@);
    assert(expected); // checks offline_removal_worktree_backlink_result with remove_workspace_offline_client::backlink_binds_both_distinct_coordinates in remove_workspace_offline::worktree_backlink_names_the_exact_workspace_and_agent
}


pub fn paused_removal_uses_the_existing_admission_for_each_phase() {
    let starting = paused_removal_child_action(AgentStatus::Starting);
    let stopping = paused_removal_child_action(AgentStatus::Stopping);
    let stopped = paused_removal_child_action(AgentStatus::Stopped);
    let deleting = paused_removal_child_action(AgentStatus::Deleting);
    let deleted = paused_removal_child_action(AgentStatus::Deleted);
    let ghost expected = starting == Some(MajorOpKind::DeleteAgent) && stopping == starting
        && stopped == starting && deleting == starting && deleted is None;
    assert(expected); // checks paused_removal_child_action_result with remove_workspace_offline_client::paused_removal_uses_the_existing_admission_for_each_phase in remove_workspace_offline::paused_removal_reuses_unfinished_children_only
}

}
