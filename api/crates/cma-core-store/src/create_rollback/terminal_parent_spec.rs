verus! {

pub open spec fn terminal_parent_step_result<R>(
    observed: CreateRollbackSnapshot<R>, step: CreateRollbackParentStep<R>,
) -> bool {
    match observed {
        CreateRollbackSnapshot::Parent(parent) => {
            &&& (step is Conflict <==> parent is None)
            &&& (parent matches Some(original) ==> step == CreateRollbackParentStep::DecodeStatus(original))
        },
        CreateRollbackSnapshot::Status { row, status } => {
            &&& (step is CheckProvisioningParent <==> status is Provisioning)
            &&& (step matches CreateRollbackParentStep::CheckProvisioningParent(original) ==> original == row)
            &&& (!(status is Provisioning) ==> step == CreateRollbackParentStep::DecodeTerminalCustody(row))
        },
        CreateRollbackSnapshot::OwnerLock { row, matched } => {
            &&& (step is Locked <==> matched == 1)
            &&& (step matches CreateRollbackParentStep::Locked(original) ==> original == row)
            &&& (matched != 1 ==> step is Conflict)
        },
    }
}

pub open spec fn terminal_parent_matches_result(
    original: &CreateRollbackParent<'_>, current: &CreateRollbackParent<'_>, equal: bool,
) -> bool {
    use cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields;
    let same_origin = (original.origin, current.origin) matches (Some(left), Some(right))
        && (left.0@, left.1@) == (right.0@, right.1@);
    let origins_match = same_origin || (original.origin is None && current.origin is None);
    let same_runtime = (original.runtime, current.runtime) matches (Some(left), Some(right))
        && exact_runtime_binding_fields(left) == exact_runtime_binding_fields(right);
    let runtimes_match = same_runtime || (original.runtime is None && current.runtime is None);
    let coordinates_match = original.owner@ == current.owner@ && original.revision == current.revision
        && origins_match && runtimes_match;
    &&& (equal ==> coordinates_match)
    &&& (coordinates_match ==> layer2_core::sandbox::same_prepared_home_result(
        original.home.as_ref(), current.home.as_ref(), equal))
}

}
