use cma_operation_runner::fenced_timeout::remove_workspace_store::*;
use cma_sandbox_domain::{lease::MajorOpKind, status::WorkspaceStatus};

#[test]
fn budget_and_binding_require_the_exact_observation() {
    assert_eq!(removal_budget_sample::<_, u64>(Ok(8)), Some(8));
    assert_eq!(removal_budget_sample::<u64, _>(Err(9)), None);
    assert_eq!(removal_binding_read::<u64>(true, Ok(true)), Some(true));
    assert_eq!(removal_binding_read::<u64>(true, Ok(false)), Some(false));
    assert_eq!(removal_binding_read(true, Err(64u64)), Some(false));
    assert_eq!(removal_binding_read::<u64>(false, Ok(true)), None);
}

#[test]
fn offline_settlement_distinguishes_removed_wait_and_original_error() {
    for (status, answer) in [
        (WorkspaceStatus::Removed, true),
        (WorkspaceStatus::Removing, false),
    ] {
        assert_eq!(
            removal_offline_result_from_store::<u64>(RemovalOfflineObservation::Workspace(status)),
            Ok(answer)
        );
    }
    assert_eq!(
        removal_offline_result_from_store::<u64>(RemovalOfflineObservation::ParentNotReady),
        Ok(false)
    );
    assert_eq!(
        removal_offline_result_from_store(RemovalOfflineObservation::Error(26u64)),
        Err(26)
    );
    assert_eq!(
        removal_offline_effect(WorkspaceStatus::Removing, Some(27u64)),
        Some(27)
    );
    assert_eq!(
        removal_offline_effect::<u64>(WorkspaceStatus::Removing, None),
        None
    );
    assert_eq!(
        removal_offline_effect(WorkspaceStatus::Ready, Some(27u64)),
        None
    );
}

#[test]
fn target_refusal_precedes_child_evidence() {
    assert_eq!(
        workspace_memory_pin(MajorOpKind::RemoveWorkspace, false),
        WorkspaceMemoryPin::Conflict
    );
    assert_eq!(
        workspace_memory_pin(MajorOpKind::RemoveWorkspace, true),
        WorkspaceMemoryPin::InspectRemovalVictims
    );
    assert_eq!(
        workspace_memory_pin(MajorOpKind::CreateWorkspace, true),
        WorkspaceMemoryPin::Pin
    );
    assert_eq!(
        workspace_memory_pin(MajorOpKind::CreateWorkspace, false),
        WorkspaceMemoryPin::Conflict
    );
}
