use cma_operation_runner::fenced_timeout::create_workspace_prepared_admission::*;
use cma_sandbox_domain::{lease::{ActiveOpLease,lease_facts},runtime_binding::{RuntimeBinding,exact_runtime_binding_fields},status::{SandboxStatus,WorkspaceStatus}};
use vstd::prelude::*;

verus! {

pub fn check_prepared_snapshot_matches() {
    let missing = prepared_snapshot_matches::<u64,u64>(Ok(None),7,|actual:u64,expected:u64| -> (same:bool) ensures same == (actual==expected), {actual==expected});
    let error = prepared_snapshot_matches::<u64,u64>(Err(31),7,|actual:u64,expected:u64| -> (same:bool) ensures same == (actual==expected), {actual==expected});
    let different = prepared_snapshot_matches::<u64,u64>(Ok(Some(9)),7,|actual:u64,expected:u64| -> (same:bool) ensures same == (actual==expected), {actual==expected});
    let exact = prepared_snapshot_matches::<u64,u64>(Ok(Some(7)),7,|actual:u64,expected:u64| -> (same:bool) ensures same == (actual==expected), {actual==expected});
    assert(missing == Ok(false) && error == Err(31) && different == Ok(false) && exact == Ok(true)); // checks prepared_snapshot_matches_result with create_workspace_prepared_admission_client::check_prepared_snapshot_matches in create_workspace_prepared_admission::snapshot_match_preserves_read_error_absence_and_exact_pair
}

pub fn check_prepared_completion_opening() {
    let invalid = prepared_completion_opening::<u64,u64,u64>(Err(19),Err(27),None);
    let missing_owner = prepared_completion_opening::<u64,u64,u64>(Ok(()),Err(27),None);
    let missing_setup = prepared_completion_opening::<u64,u64,u64>(Ok(()),Ok(7),None);
    let accepted = prepared_completion_opening::<u64,u64,u64>(Ok(()),Ok(7),Some(9));
    assert(invalid == Err(19) && missing_owner == Err(27) && missing_setup == Ok(None) && accepted == Ok(Some((7,9)))); // checks prepared_completion_opening_result with create_workspace_prepared_admission_client::check_prepared_completion_opening in create_workspace_prepared_admission::opening_preserves_proof_ownership_and_setup_order
}

pub fn check_prepared_receipt_admission(runtime:&RuntimeBinding, replaced:&RuntimeBinding, lease:&ActiveOpLease, rollback:&ActiveOpLease)
    requires lease_facts(lease).0 == "create:"@ + "sandbox"@,
        lease_facts(lease).1 is ClaimPreparedSandbox, lease_facts(lease).7 is Executing,
        lease_facts(rollback).7 is FencingRollback,
        exact_runtime_binding_fields(runtime).0 != exact_runtime_binding_fields(replaced).0,
{
    let parent = PreparedAdmittedParent {sandbox:"sandbox",owner:"owner",lifecycle_operation:Some("lifecycle"),runtime:Some(runtime),delivered:true,capturing:false,status:SandboxStatus::Provisioning,operation_lease:Some(lease)};
    let execution = PreparedExecutionFields {depth:7,command_seconds:30,total_seconds:60};
    let child = PreparedAdmittedWorkspace {profile_slot:Some(0),owner:"owner",parent:"sandbox",workspace:"workspace",name:"project",path:"path",empty:true,execution:Some(execution),status:WorkspaceStatus::Preparing,has_work_lease:true,resolved_commit:None};
    let proof = PreparedReceiptAdmission {owner:"owner",lifecycle_operation:"lifecycle",runtime:Some(runtime),workspace:"workspace",name:"project",path:"path",execution,commit:"commit"};
    let accepted = prepared_receipt_admission(parent,child,proof);
    let active = prepared_receipt_admission(PreparedAdmittedParent {status:SandboxStatus::Active,..parent},PreparedAdmittedWorkspace {resolved_commit:Some("commit"),..child},proof);
    let wrong_parent = prepared_receipt_admission(PreparedAdmittedParent {owner:"foreign",..parent},child,proof);
    let wrong_origin = prepared_receipt_admission(PreparedAdmittedParent {lifecycle_operation:Some("foreign"),..parent},child,proof);
    let changed_runtime = prepared_receipt_admission(PreparedAdmittedParent {runtime:Some(replaced),..parent},child,proof);
    let capture = prepared_receipt_admission(PreparedAdmittedParent {capturing:true,..parent},child,proof);
    let undelivered = prepared_receipt_admission(PreparedAdmittedParent {delivered:false,..parent},child,proof);
    let status = prepared_receipt_admission(PreparedAdmittedParent {status:SandboxStatus::Retiring,..parent},child,proof);
    let fenced = prepared_receipt_admission(PreparedAdmittedParent {operation_lease:Some(rollback),..parent},child,proof);
    let no_lease = prepared_receipt_admission(PreparedAdmittedParent {operation_lease:None,..parent},child,proof);
    let slot = prepared_receipt_admission(parent,PreparedAdmittedWorkspace {profile_slot:Some(1),..child},proof);
    let child_owner = prepared_receipt_admission(parent,PreparedAdmittedWorkspace {owner:"foreign",..child},proof);
    let child_parent = prepared_receipt_admission(parent,PreparedAdmittedWorkspace {parent:"foreign",..child},proof);
    let id = prepared_receipt_admission(parent,PreparedAdmittedWorkspace {workspace:"foreign",..child},proof);
    let name = prepared_receipt_admission(parent,PreparedAdmittedWorkspace {name:"foreign",..child},proof);
    let path = prepared_receipt_admission(parent,PreparedAdmittedWorkspace {path:"foreign",..child},proof);
    let source = prepared_receipt_admission(parent,PreparedAdmittedWorkspace {empty:false,..child},proof);
    let execution = prepared_receipt_admission(parent,PreparedAdmittedWorkspace {execution:Some(PreparedExecutionFields {depth:8,..execution}),..child},proof);
    let child_status = prepared_receipt_admission(parent,PreparedAdmittedWorkspace {status:WorkspaceStatus::Ready,..child},proof);
    let no_custody = prepared_receipt_admission(parent,PreparedAdmittedWorkspace {has_work_lease:false,..child},proof);
    let commit = prepared_receipt_admission(parent,PreparedAdmittedWorkspace {resolved_commit:Some("foreign"),..child},proof);
    proof { reveal_strlit("create:"); reveal_strlit("create:sandbox"); reveal_strlit("sandbox"); reveal_strlit("owner"); reveal_strlit("foreign"); reveal_strlit("lifecycle"); reveal_strlit("workspace"); reveal_strlit("project"); reveal_strlit("path"); reveal_strlit("commit");
        assert("foreign"@[0] != "owner"@[0]);
        assert("foreign"@ != "owner"@);
        assert("foreign"@[0] != "lifecycle"@[0]);
        assert("foreign"@ != "lifecycle"@);
        assert("foreign"@[0] != "sandbox"@[0]);
        assert("foreign"@ != "sandbox"@);
        assert("foreign"@[0] != "workspace"@[0]);
        assert("foreign"@ != "workspace"@);
        assert("foreign"@[0] != "project"@[0]);
        assert("foreign"@ != "project"@);
        assert("foreign"@[0] != "path"@[0]);
        assert("foreign"@ != "path"@);
        assert("foreign"@[0] != "commit"@[0]);
        assert("foreign"@ != "commit"@);
    }
    assert(!slot); // checks prepared_receipt_admission_result with create_workspace_prepared_admission_client::check_prepared_receipt_admission in create_workspace_prepared_admission::prepared_admission_requires_exact_parent_and_workspace
    assert(accepted);
    assert(active);
    assert(!wrong_parent);
    assert(!wrong_origin);
    assert(!changed_runtime);
    assert(!capture);
    assert(!undelivered);
    assert(!status);
    assert(!fenced);
    assert(!no_lease);
    assert(!child_owner);
    assert(!child_parent);
    assert(!id);
    assert(!name);
    assert(!path);
    assert(!source);
    assert(!execution);
    assert(!child_status);
    assert(!no_custody);
    assert(!commit);
}

proof fn prepared_snapshot_matches_has_one_answer<T, E, F: FnOnce(T, T) -> bool>(
    observed: Result<Option<T>, E>, expected: T, same: F,
    first: Result<bool, E>, second: Result<bool, E>,
)
    requires
        prepared_snapshot_comparison_bound(observed, expected, same),
        prepared_snapshot_matches_result(observed, expected, same, first),
        prepared_snapshot_matches_result(observed, expected, same, second),
    ensures first == second,
{
    if let Ok(Some(actual)) = observed {
        let left = choose|answer: bool| #[trigger] same.ensures((actual, expected), answer) && first == Ok(answer);
        let right = choose|answer: bool| #[trigger] same.ensures((actual, expected), answer) && second == Ok(answer);
        assert(left == right);
    }
}

}
