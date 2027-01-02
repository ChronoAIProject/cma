use cma_operation_runner::fenced_timeout::create_workspace_terminal_frame::*;
use cma_sandbox_domain::{SandboxModelError,status::WorkspaceStatus};
use vstd::prelude::*;

verus! {

pub fn check_workspace_transition_frame() {
    let ready = workspace_transition_frame::<u64,u64>(WorkspaceStatus::Preparing, WorkspaceStatus::Ready, 7, true, None, 51, Some(19), Some(23));
    let removed = workspace_transition_frame::<u64,u64>(WorkspaceStatus::Removing, WorkspaceStatus::Removed, 8, false, None, 52, Some(19), Some(23));
    let fail = workspace_transition_frame::<u64,u64>(WorkspaceStatus::Preparing, WorkspaceStatus::Failed, 9, false, Some(31), 53, Some(19), Some(23));
    let shape = workspace_transition_frame::<u64,u64>(WorkspaceStatus::Removed, WorkspaceStatus::Ready, u64::MAX, false, Some(31), 55, None, None);
    let edge = workspace_transition_frame::<u64,u64>(WorkspaceStatus::Removed, WorkspaceStatus::Ready, u64::MAX, false, None, 55, None, None);
    let commit = workspace_transition_frame::<u64,u64>(WorkspaceStatus::Preparing, WorkspaceStatus::Ready, u64::MAX, false, None, 55, None, None);
    let revision = workspace_transition_frame::<u64,u64>(WorkspaceStatus::Preparing, WorkspaceStatus::Ready, u64::MAX, true, None, 55, None, None);
    assert((ready matches Ok(frame) && frame.status is Ready && frame.failure is None && frame.revision == 8 && frame.ready_at == Some(51) && frame.removed_at == Some(23)) && (removed matches Ok(frame) && frame.status is Removed && frame.revision == 9 && frame.ready_at == Some(19) && frame.removed_at == Some(52)) && (fail matches Ok(frame) && frame.status is Failed && frame.failure == Some(31) && frame.revision == 10 && frame.ready_at == Some(19) && frame.removed_at == Some(23)) && shape == Err(SandboxModelError::InvalidValue { field: "workspace.failed" }) && (edge matches Err(SandboxModelError::InvalidTransition { resource, from, to }) && resource@ == "workspace"@ && from@ == "removed"@ && to@ == "ready"@) && commit == Err(SandboxModelError::InvalidValue { field: "workspace.resolved_commit" }) && revision == Err(SandboxModelError::InvalidValue { field: "workspace.revision" })); // checks workspace_transition_frame_result with create_workspace_terminal_frame_client::check_workspace_transition_frame in create_workspace_terminal_frame::workspace_transition_keeps_exact_fields_and_refusal_priority
}

pub fn check_workspace_recovery_settlement() {
    let absent = workspace_recovery_settlement::<u64,u64>(None, "effect", None, WorkspaceRecoverySource::Snapshot(Some(7)));
    let foreign = workspace_recovery_settlement::<u64,u64>(Some("foreign"), "effect", None, WorkspaceRecoverySource::Snapshot(Some(7)));
    let good = workspace_recovery_settlement::<u64,u64>(Some("effect"), "effect", None, WorkspaceRecoverySource::Snapshot(Some(7)));
    let absent_commit = workspace_recovery_settlement::<u64,u64>(Some("effect"), "effect", None, WorkspaceRecoverySource::Snapshot(None));
    let other = workspace_recovery_settlement::<u64,u64>(Some("effect"), "effect", None, WorkspaceRecoverySource::Other);
    let failure = workspace_recovery_settlement::<u64,u64>(Some("effect"), "effect", Some(19), WorkspaceRecoverySource::Snapshot(Some(7)));
    proof { reveal_strlit("effect"); reveal_strlit("foreign"); }
    assert(absent is None && foreign is None && (good matches Some(plan) && plan.failure is None && plan.source_commit == WorkspaceRecoverySourceWrite::Replace(Some(7))) && (absent_commit matches Some(plan) && plan.failure is None && plan.source_commit == WorkspaceRecoverySourceWrite::Replace(None)) && (other matches Some(plan) && plan.failure is None && plan.source_commit is Keep) && (failure matches Some(plan) && plan.failure == Some(19) && plan.source_commit is Keep)); // checks workspace_recovery_settlement_result with create_workspace_terminal_frame_client::check_workspace_recovery_settlement in create_workspace_terminal_frame::recovery_settlement_keeps_exact_last_attempt_and_source
}

pub fn check_workspace_recovery_name() {
    let matched = workspace_recovery_name::<u64>(Ok("project".to_owned()), "project", 7);
    let different = workspace_recovery_name::<u64>(Ok("foreign".to_owned()), "project", 7);
    let corrupt = workspace_recovery_name(Err(13u64), "project", 7);
    proof { reveal_strlit("project"); reveal_strlit("foreign"); assert("project"@[0] != "foreign"@[0]); }
    assert(matched == Ok(()) && different == Err(7) && corrupt == Err(13)); // checks workspace_recovery_name_result with create_workspace_terminal_frame_client::check_workspace_recovery_name in create_workspace_terminal_frame::workspace_recovery_retains_the_exact_profile_name_error
}

}
