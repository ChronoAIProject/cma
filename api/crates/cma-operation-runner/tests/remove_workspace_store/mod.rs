use cma_operation_runner::fenced_timeout::remove_workspace_store::*;
use cma_operation_runner::removal::RemovalCascade;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::WorkspaceStatus,
};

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

#[test]
fn locked_removal_parent_requires_the_full_original_row() {
    let captured = (7, 10);
    let changed = (7, 11);
    assert!(memory_removal_locked_parent(
        Some(&captured),
        &captured,
        PartialEq::eq
    ));
    assert!(!memory_removal_locked_parent(
        Some(&changed),
        &captured,
        PartialEq::eq
    ));
    assert!(!memory_removal_locked_parent(
        None,
        &captured,
        |_, _| panic!("missing parent may not compare")
    ));
}

#[test]
fn removal_cascade_separates_executing_and_rollback_after_roster() {
    for (phase, pending) in [
        (OpExecPhase::Executing, RemovalCascade::StageChildControls),
        (
            OpExecPhase::FencingRollback,
            RemovalCascade::WaitForFinality,
        ),
    ] {
        assert_eq!(removal_cascade_in_phase(true, false, phase), pending);
        assert_eq!(
            removal_cascade_in_phase(true, true, phase),
            RemovalCascade::Terminal
        );
        assert_eq!(
            removal_cascade_in_phase(false, false, phase),
            RemovalCascade::Refuse
        );
        assert_eq!(
            removal_cascade_in_phase(false, true, phase),
            RemovalCascade::Refuse
        );
    }
}

#[test]
fn memory_publication_reads_terminal_victims_only_after_authority() {
    use std::cell::Cell;

    let reads = Cell::new(0);
    for (kind, phase, now, terminal, publish, count) in [
        (MajorOpKind::CreateWorkspace, OpExecPhase::FencingRollback, 99, true, false, 0),
        (MajorOpKind::RemoveWorkspace, OpExecPhase::Executing, 100, true, false, 0),
        (MajorOpKind::RemoveWorkspace, OpExecPhase::Executing, 99, true, true, 1),
        (MajorOpKind::RemoveWorkspace, OpExecPhase::FencingRollback, 101, false, false, 2),
        (MajorOpKind::RemoveWorkspace, OpExecPhase::FencingRollback, 101, true, true, 3),
    ] {
        assert_eq!(
            memory_removal_publication(kind, phase, now, 100, || {
                reads.set(reads.get() + 1);
                terminal
            }),
            publish,
        );
        assert_eq!(reads.get(), count);
    }
}
