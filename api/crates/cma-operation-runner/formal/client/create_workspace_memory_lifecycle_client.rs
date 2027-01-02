use cma_operation_runner::fenced_timeout::create_workspace_memory_lifecycle::*;
use cma_sandbox_domain::{lease::{MajorOpKind, OpExecPhase}, status::{SandboxStatus, WorkspaceStatus}};
use vstd::prelude::*;

verus! {

pub fn check_memory_initialization_reconcile() {
    use MemoryReconcileObservation as Observation;
    use MemoryReconcileNext as Next;
    let absent = memory_initialization_reconcile::<u64,u64,u64,u64>(Observation::Pin(None));
    let pin = memory_initialization_reconcile::<u64,u64,u64,u64>(Observation::Pin(Some(7)));
    let missing = memory_initialization_reconcile::<u64,u64,u64,u64>(Observation::Parent { pin: 7, owner: "owner", parent: None });
    let foreign = memory_initialization_reconcile::<u64,u64,u64,u64>(Observation::Parent { pin: 7, owner: "owner", parent: Some(("other", SandboxStatus::Retiring, 11)) });
    let retiring = memory_initialization_reconcile::<u64,u64,u64,u64>(Observation::Parent { pin: 7, owner: "owner", parent: Some(("owner", SandboxStatus::Retiring, 11)) });
    let retired = memory_initialization_reconcile::<u64,u64,u64,u64>(Observation::Parent { pin: 7, owner: "owner", parent: Some(("owner", SandboxStatus::Retired, 11)) });
    let active = memory_initialization_reconcile::<u64,u64,u64,u64>(Observation::Parent { pin: 7, owner: "owner", parent: Some(("owner", SandboxStatus::Active, 13)) });
    let observed = memory_initialization_reconcile::<u64,u64,u64,u64>(Observation::Target(Ok(17)));
    let conflict = memory_initialization_reconcile::<u64,u64,u64,u64>(Observation::Target(Err(MemoryReconcileTargetError::Conflict)));
    let corrupt = memory_initialization_reconcile::<u64,u64,u64,u64>(Observation::Target(Err(MemoryReconcileTargetError::Other(19))));
    proof {
        reveal_strlit("owner"); reveal_strlit("other");
        assert("owner"@[1] != "other"@[1]);
    }
    assert(absent is Continue && pin == Next::ReadParent(7) && missing is Conflict && foreign is Conflict && retiring is Continue && retired is Continue && active == Next::CheckTarget { pin: 7, parent: 13 } && observed == Next::Compare(Some(17)) && conflict == Next::Compare(None) && corrupt == Next::Error(19)); // checks memory_initialization_reconcile_result with create_workspace_memory_lifecycle_client::check_memory_initialization_reconcile in create_workspace_memory_lifecycle::memory_reconcile_retains_actual_parent_and_target
}

pub fn check_memory_workspace_claim_route() {
    use MemoryClaimRoute as Route;
    let first = memory_workspace_claim_route::<u64>(Some(MajorOpKind::CreateWorkspace), None);
    let incumbent = memory_workspace_claim_route(Some(MajorOpKind::CreateWorkspace), Some(7u64));
    let remove = memory_workspace_claim_route(Some(MajorOpKind::RemoveWorkspace), Some(11u64));
    let missing = memory_workspace_claim_route::<u64>(Some(MajorOpKind::RemoveWorkspace), None);
    let refused = memory_workspace_claim_route(None, Some(13u64));
    let empty = memory_workspace_claim_route::<u64>(None, None);
    assert(first == Route::Create(None) && incumbent == Route::Create(Some(7)) && remove == Route::Remove(11) && missing is Decline && refused is Decline && empty is Decline); // checks memory_workspace_claim_route_result with create_workspace_memory_lifecycle_client::check_memory_workspace_claim_route in create_workspace_memory_lifecycle::memory_claim_route_requires_the_actual_effect
}

pub fn check_memory_numbered_expiry() {
    let negative = memory_numbered_expiry(-1);
    let minimum = memory_numbered_expiry(i64::MIN);
    let zero = memory_numbered_expiry(0);
    let positive = memory_numbered_expiry(13);
    let maximum = memory_numbered_expiry(i64::MAX);
    assert(negative is None && minimum is None && zero == Some(0) && positive == Some(13) && maximum == Some(i64::MAX as u64)); // checks memory_numbered_expiry_result with create_workspace_memory_lifecycle_client::check_memory_numbered_expiry in create_workspace_memory_lifecycle::memory_numbered_expiry_keeps_the_checked_value
}

pub fn check_memory_workspace_expectation() {
    let same = |a: u64, b: u64| -> (answer: bool) ensures answer == (a == b), { a == b };
    proof {
        assert(same.ensures((7u64,7u64),true));
        assert(same.ensures((7u64,8u64),false));
    }
    let absent = memory_workspace_expectation(None, 8u64, same);
    let equal = memory_workspace_expectation(Some(7u64), 7u64, same);
    let different = memory_workspace_expectation(Some(7u64), 8u64, same);
    assert(absent && equal && !different); // checks memory_workspace_expectation_result with create_workspace_memory_lifecycle_client::check_memory_workspace_expectation in create_workspace_memory_lifecycle::memory_expectation_uses_the_exact_aggregate_comparison
}

pub fn check_memory_timestamp_millis() {
    let missing = memory_timestamp_millis(None);
    let zero = memory_timestamp_millis(Some(0));
    let positive = memory_timestamp_millis(Some(13));
    let boundary = memory_timestamp_millis(Some((i64::MAX as u64) / 1_000));
    let overflow = memory_timestamp_millis(Some((i64::MAX as u64) / 1_000 + 1));
    let maximum = memory_timestamp_millis(Some(u64::MAX));
    assert(missing is None && zero == Some(0) && positive == Some(13_000) && boundary == Some(9_223_372_036_854_775_000i64) && overflow is None && maximum is None); // checks memory_timestamp_millis_result with create_workspace_memory_lifecycle_client::check_memory_timestamp_millis in create_workspace_memory_lifecycle::memory_timestamp_conversion_preserves_exact_boundary
}

pub fn check_memory_expiry_write() {
    let write = memory_expiry_write(Some(OpExecPhase::FencingRollback), Some(7u64));
    let missing = memory_expiry_write::<u64>(Some(OpExecPhase::FencingRollback), None);
    let refused = memory_expiry_write(None, Some(11u64));
    let absent = memory_expiry_write::<u64>(None, None);
    assert(write == Some((7,OpExecPhase::FencingRollback)) && missing is None && refused is None && absent is None); // checks memory_expiry_write_result with create_workspace_memory_lifecycle_client::check_memory_expiry_write in create_workspace_memory_lifecycle::memory_expiry_requires_selected_phase_and_effect
}

pub fn check_memory_ready_commit() {
    let valid = memory_ready_commit::<u64,u64>(Ok(()), Some(7));
    let absent = memory_ready_commit::<u64,u64>(Ok(()), None);
    let invalid = memory_ready_commit::<u64,u64>(Err(11), Some(13));
    let invalid_absent = memory_ready_commit::<u64,u64>(Err(17), None);
    assert(valid == Ok(7) && absent == Err(MemoryReadyCommitError::Missing) && invalid == Err(MemoryReadyCommitError::Invalid(11)) && invalid_absent == Err(MemoryReadyCommitError::Invalid(17))); // checks memory_ready_commit_result with create_workspace_memory_lifecycle_client::check_memory_ready_commit in create_workspace_memory_lifecycle::memory_ready_commit_keeps_normalization_error_priority
}

pub fn check_memory_discard_write() {
    let written = memory_discard_write::<u64,u64,u64>(Ok(7), 11, "original", 13);
    let failed = memory_discard_write::<u64,u64,u64>(Err(17), 19, "other", 23);
    proof { reveal_strlit("original"); }
    assert((written matches Ok((workspace,effect,operation,fence)) && workspace == 7 && effect == 11 && operation@ == "original"@ && fence == 13) && failed == Err(17)); // checks memory_discard_write_result with create_workspace_memory_lifecycle_client::check_memory_discard_write in create_workspace_memory_lifecycle::memory_discard_write_requires_terminal_success
}


pub fn check_lifecycle_workspace_child() {
    let base = LifecycleWorkspaceChild {
        parent_owner: "owner", child_owner: "owner", parent_id: "parent", child_parent: "parent",
        profile_slot: Some(0), profile_matches: true, status: WorkspaceStatus::Preparing, failed: false, removed: false,
    };
    let preparing = lifecycle_workspace_child(base);
    let ready = lifecycle_workspace_child(LifecycleWorkspaceChild { status: WorkspaceStatus::Ready, ..base });
    let wrong_owner = lifecycle_workspace_child(LifecycleWorkspaceChild { child_owner: "other", ..base });
    let wrong_parent = lifecycle_workspace_child(LifecycleWorkspaceChild { child_parent: "other", ..base });
    let manual = lifecycle_workspace_child(LifecycleWorkspaceChild { profile_slot: None, ..base });
    let wrong_profile = lifecycle_workspace_child(LifecycleWorkspaceChild { profile_matches: false, ..base });
    let removing = lifecycle_workspace_child(LifecycleWorkspaceChild { status: WorkspaceStatus::Removing, ..base });
    let failed = lifecycle_workspace_child(LifecycleWorkspaceChild { failed: true, ..base });
    let removed = lifecycle_workspace_child(LifecycleWorkspaceChild { removed: true, ..base });
    proof {
        reveal_strlit("owner"); reveal_strlit("other"); reveal_strlit("parent");
        assert("owner"@[1] != "other"@[1]);
        assert("other"@.len() != "parent"@.len());
    }
    assert(preparing && ready && !wrong_owner && !wrong_parent && !manual && !wrong_profile && !removing && !failed && !removed); // checks lifecycle_workspace_child_result with create_workspace_memory_lifecycle_client::check_lifecycle_workspace_child in create_workspace_memory_lifecycle::lifecycle_child_requires_actual_owner_parent_profile_and_state
}

pub fn check_lifecycle_workspace_deferral() {
    let both_missing = lifecycle_workspace_deferral(true,true,WorkspaceStatus::Preparing,false,false,false);
    let no_credential = lifecycle_workspace_deferral(true,true,WorkspaceStatus::Preparing,false,false,true);
    let no_runtime = lifecycle_workspace_deferral(true,true,WorkspaceStatus::Preparing,false,true,false);
    let ready = lifecycle_workspace_deferral(true,true,WorkspaceStatus::Preparing,false,true,true);
    let manual = lifecycle_workspace_deferral(false,true,WorkspaceStatus::Preparing,false,false,false);
    let foreign = lifecycle_workspace_deferral(true,false,WorkspaceStatus::Preparing,false,false,false);
    let settled = lifecycle_workspace_deferral(true,true,WorkspaceStatus::Ready,false,false,false);
    let recovery = lifecycle_workspace_deferral(true,true,WorkspaceStatus::Preparing,true,false,false);
    assert(both_missing && no_credential && no_runtime && !ready && !manual && !foreign && !settled && !recovery); // checks lifecycle_workspace_deferral_result with create_workspace_memory_lifecycle_client::check_lifecycle_workspace_deferral in create_workspace_memory_lifecycle::lifecycle_deferral_requires_preparation_without_recovery
}

pub proof fn memory_workspace_expectation_has_one_answer<W,F: FnOnce(W,W) -> bool>(expected: Option<W>, current: W, same: F, first: bool, second: bool)
    requires
        memory_workspace_expectation_bound(expected,current,same),
        memory_workspace_expectation_result(expected,current,same,first),
        memory_workspace_expectation_result(expected,current,same,second),
    ensures first == second,
{
}

}
