verus! {

use cma_sandbox_domain::{
    lease::lease_facts,
    runtime_binding::exact_runtime_binding_fields,
};

#[verifier::prophetic]
pub open spec fn prepared_snapshot_comparison_bound<T,E,F: FnOnce(T,T)->bool>(observed: Result<Option<T>,E>, expected: T, same: F) -> bool {
    observed matches Ok(Some(actual)) ==> {
        &&& same.requires((actual,expected))
        &&& forall|x: bool,y: bool| #[trigger] same.ensures((actual,expected),x) && #[trigger] same.ensures((actual,expected),y) ==> x == y
    }
}

#[verifier::prophetic]
pub open spec fn prepared_snapshot_matches_result<T,E,F: FnOnce(T,T)->bool>(observed: Result<Option<T>,E>, expected: T, same: F, result: Result<bool,E>) -> bool {
    &&& (result is Ok <==> observed is Ok)
    &&& (result matches Err(error) ==> observed == Err(error))
    &&& (observed == Ok(None) ==> (result matches Ok(answer) && !answer))
    &&& (observed matches Ok(Some(actual)) ==> exists|answer: bool| #[trigger] same.ensures((actual,expected),answer) && result == Ok(answer))
}

pub open spec fn prepared_completion_opening_result<O,S,E>(validation: Result<(),E>, ownership: Result<O,E>, setup: Option<S>, result: Result<Option<(O,S)>,E>) -> bool {
    &&& (result is Ok <==> validation is Ok && ownership is Ok)
    &&& (result matches Err(error) ==> validation == Err(error) || validation is Ok && ownership == Err(error))
    &&& (result == Ok(None) <==> validation is Ok && ownership is Ok && setup is None)
    &&& (result matches Ok(Some((owner,receipt))) ==> ownership == Ok(owner) && setup == Some(receipt))
}

pub open spec fn prepared_receipt_admission_result(parent: PreparedAdmittedParent<'_>, workspace: PreparedAdmittedWorkspace<'_>, proof: PreparedReceiptAdmission<'_>, allowed: bool) -> bool {
    let runtime = (parent.runtime,proof.runtime) matches (Some(current),Some(expected))
        && {
            let current = exact_runtime_binding_fields(current);
            let expected = exact_runtime_binding_fields(expected);
            (current.0,current.1,current.2,current.3) == (expected.0,expected.1,expected.2,expected.3)
        };
    let bootstrapping = parent.operation_lease matches Some(lease) && {
        let lease = lease_facts(lease);
        lease.0 == "create:"@ + parent.sandbox@ && lease.1 is ClaimPreparedSandbox && lease.7 is Executing
    };
    let execution = workspace.execution matches Some(actual)
        && (actual.depth,actual.command_seconds,actual.total_seconds) == (proof.execution.depth,proof.execution.command_seconds,proof.execution.total_seconds);
    let commit = workspace.resolved_commit is None || (workspace.resolved_commit matches Some(commit) && commit@ == proof.commit@);
    let lifecycle = parent.lifecycle_operation matches Some(operation) && operation@ == proof.lifecycle_operation@;
    let exact = lifecycle && runtime && bootstrapping && execution && commit
        && parent.owner@ == proof.owner@ && workspace.owner@ == proof.owner@
        && workspace.parent@ == parent.sandbox@ && workspace.workspace@ == proof.workspace@
        && workspace.name@ == proof.name@ && workspace.path@ == proof.path@
        && workspace.profile_slot == Some(0) && workspace.empty
        && workspace.status is Preparing && workspace.has_work_lease
        && parent.delivered && !parent.capturing && (parent.status is Provisioning || parent.status is Active);
    allowed <==> exact
}

}
