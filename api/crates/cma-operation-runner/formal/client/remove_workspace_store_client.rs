use cma_operation_runner::fenced_timeout::remove_workspace_store::*;
use cma_sandbox_domain::{lease::MajorOpKind, status::WorkspaceStatus};
use vstd::prelude::*;

verus! {

pub fn budget_uses_the_success_and_not_the_error_payload() {
    let available = removal_budget_sample::<u64, u64>(Ok(8));
    let missing = removal_budget_sample::<u64, u64>(Err(9));
    assert(available == Some(8) && missing is None); // checks removal_budget_sample_result with remove_workspace_store_client::budget_uses_the_success_and_not_the_error_payload in remove_workspace_store::budget_and_binding_require_the_exact_observation
}

pub fn a_bound_read_requires_a_positive_boolean() {
    let yes = removal_binding_read::<u64>(true, Ok(true));
    let denied = removal_binding_read::<u64>(true, Ok(false));
    let malformed = removal_binding_read(true, Err(64u64));
    let absent = removal_binding_read::<u64>(false, Ok(true));
    assert(yes == Some(true) && denied == Some(false) && malformed == Some(false) && absent is None); // checks removal_binding_read_result with remove_workspace_store_client::a_bound_read_requires_a_positive_boolean in remove_workspace_store::budget_and_binding_require_the_exact_observation
}

pub fn offline_completion_requires_removed_and_keeps_any_other_error() {
    let removed = removal_offline_result_from_store::<u64>(RemovalOfflineObservation::Workspace(WorkspaceStatus::Removed));
    let pending = removal_offline_result_from_store::<u64>(RemovalOfflineObservation::Workspace(WorkspaceStatus::Removing));
    let wait = removal_offline_result_from_store::<u64>(RemovalOfflineObservation::ParentNotReady);
    let failed = removal_offline_result_from_store(RemovalOfflineObservation::Error(26u64));
    assert(removed == Ok(true) && pending == Ok(false) && wait == Ok(false) && failed == Err(26)); // checks removal_memory_offline_result with remove_workspace_store_client::offline_completion_requires_removed_and_keeps_any_other_error in remove_workspace_store::offline_settlement_distinguishes_removed_wait_and_original_error
}

pub fn offline_uses_only_the_present_effect_of_a_removing_workspace() {
    let observed = removal_offline_effect(WorkspaceStatus::Removing, Some(27u64));
    let absent = removal_offline_effect::<u64>(WorkspaceStatus::Removing, None);
    let ready = removal_offline_effect(WorkspaceStatus::Ready, Some(27u64));
    assert(observed == Some(27) && absent is None && ready is None); // checks removal_offline_effect_result with remove_workspace_store_client::offline_uses_only_the_present_effect_of_a_removing_workspace in remove_workspace_store::offline_settlement_distinguishes_removed_wait_and_original_error
}

pub fn pin_reads_the_victims_only_after_its_target_guard() {
    let denied = workspace_memory_pin(MajorOpKind::RemoveWorkspace, false);
    let removal = workspace_memory_pin(MajorOpKind::RemoveWorkspace, true);
    let create = workspace_memory_pin(MajorOpKind::CreateWorkspace, true);
    assert(denied is Conflict && removal is InspectRemovalVictims && create is Pin); // checks workspace_memory_pin_result with remove_workspace_store_client::pin_reads_the_victims_only_after_its_target_guard in remove_workspace_store::target_refusal_precedes_child_evidence
}

}
